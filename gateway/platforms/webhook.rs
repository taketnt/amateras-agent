//! Receive authenticated webhooks within one profile. Scheduling and transport remain explicit.
pub use super::webhook_delivery::route_from_chat_id;
use super::{
    webhook_batch::{self, Added, CronEventBatcher, QueuedEvent},
    webhook_coalesce::{self, Event, WebhookCoalescer},
    webhook_filters::WebhookRouteProcessor,
    webhook_replay,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};

pub enum VerifiedSignature<'a> {
    Standard(&'a str),
    V2(&'a str),
    Github,
    Linear,
    Gitlab,
}
pub fn delivery_id(family: VerifiedSignature<'_>, body: &[u8]) -> Option<String> {
    let mut hash = Sha256::new();
    match family {
        VerifiedSignature::Standard(id) => return (!id.is_empty()).then(|| id.to_owned()),
        VerifiedSignature::V2(stamp) => {
            stamp.parse::<i64>().ok()?;
            hash.update(stamp.as_bytes());
            hash.update(b".");
        }
        VerifiedSignature::Github | VerifiedSignature::Linear | VerifiedSignature::Gitlab => {}
    }
    hash.update(body);
    Some(format!("sha256:{:x}", hash.finalize()))
}
pub fn session_chat_id(profile: &str, route: &str, id: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let profile = if profile.is_empty() {
        "default"
    } else {
        profile
    };
    let data = json!([profile, route, id]).to_string();
    let mut out = String::from("webhook:v2:");
    let (mut acc, mut bits) = (0u16, 0);
    for byte in data.bytes() {
        acc = (acc << 8) | u16::from(byte);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(TABLE[((acc >> bits) & 63) as usize] as char)
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(TABLE[(acc << (6 - bits)) as usize] as char)
    }
    out
}
pub fn route_allows_profile(config: &Value, profile: &str) -> bool {
    let name = match config.get("profile") {
        None => "default",
        Some(v) => v.as_str().unwrap_or_default().trim(),
    };
    !name.is_empty()
        && name
            == if profile.is_empty() {
                "default"
            } else {
                profile
            }
}
pub struct Request<'a> {
    pub route: &'a str,
    pub config: &'a Value,
    pub body: &'a [u8],
    pub headers: &'a Value,
    pub event_type: &'a str,
    pub now: f64,
}
pub enum Admission {
    Duplicate,
    Filtered,
    Queued,
    Immediate(Event),
}
pub struct WebhookAdapter {
    pub home: PathBuf,
    pub profile: String,
    pub limit: usize,
    pub batches: CronEventBatcher,
    pub coalescer: WebhookCoalescer,
    windows: BTreeMap<String, VecDeque<f64>>,
}
impl WebhookAdapter {
    pub fn new(home: PathBuf, profile: String) -> Self {
        Self {
            home,
            profile: if profile.is_empty() {
                "default".into()
            } else {
                profile
            },
            limit: 30,
            batches: Default::default(),
            coalescer: Default::default(),
            windows: Default::default(),
        }
    }
    pub fn record_rate_limit_hit(&mut self, route: &str, now: f64) -> bool {
        if !now.is_finite() {
            return false;
        }
        let w = self.windows.entry(route.to_owned()).or_default();
        while w.front().is_some_and(|t| *t < now - 60.0) {
            w.pop_front();
        }
        if w.len() >= self.limit {
            return false;
        }
        w.push_back(now);
        true
    }
    /// Only for non-durable routes. Durable agent requests use the session admission repository.
    /// The verifier must authenticate the exact body and enforce the route's signature policy.
    pub fn receive<'a>(
        &mut self,
        request: Request<'a>,
        host: &dyn super::webhook_filters::FilterHost,
        verify: impl FnOnce(&Request<'a>) -> Option<VerifiedSignature<'a>>,
        prepare: impl FnOnce(&Value) -> Option<Event>,
    ) -> Result<Admission, u16> {
        let Request {
            route,
            config,
            body,
            headers,
            event_type,
            now,
        } = request;
        if !config.is_object() || !route_allows_profile(config, &self.profile) {
            return Err(404);
        }
        let batch = webhook_batch::validate_batch_config(config).map_err(|_| 400u16)?;
        let coalesce = webhook_coalesce::validate_coalesce_config(config).map_err(|_| 400u16)?;
        let id = delivery_id(verify(&request).ok_or(401u16)?, body).ok_or(401u16)?;
        if !self.record_rate_limit_hit(route, now) {
            return Err(429);
        }
        let payload: Value = serde_json::from_slice(body).map_err(|_| 400u16)?;
        let processor = WebhookRouteProcessor {
            host,
            payload: &payload,
            headers,
            event_type,
        };
        if !processor.route_filters_match(config) {
            return Ok(Admission::Filtered);
        }
        let Some(mut event) = prepare(&payload) else {
            return Ok(Admission::Filtered);
        };
        event.event_type = event_type.to_owned();
        event.route = route.to_owned();
        event.payload = payload;
        event.delivery_id = id.clone();
        let receipt =
            webhook_replay::claim(&self.home, route, &id, now, 3600.0).map_err(|_| 503u16)?;
        if !receipt.fresh {
            return Ok(Admission::Duplicate);
        }
        if let Some(settings) = batch {
            let key = webhook_batch::batch_key(
                Some(&self.profile),
                config["cron_job"].as_str().ok_or(400u16)?,
            );
            let queued = QueuedEvent {
                delivery_id: id.clone(),
                route_name: event.route,
                event_type: event.event_type,
                prompt: event.prompt,
            };
            return match self.batches.add(key, queued, settings, now) {
                Added::Queued => Ok(Admission::Queued),
                Added::Duplicate => Ok(Admission::Duplicate),
                Added::Full => {
                    webhook_replay::release(&self.home, route, &[id]).map_err(|_| 503u16)?;
                    Err(429)
                }
            };
        }
        if let Some(settings) = coalesce {
            return Ok(self
                .coalescer
                .enqueue(&settings, event, now, render_key)
                .map_or(Admission::Queued, Admission::Immediate));
        }
        Ok(Admission::Immediate(event))
    }
}
fn render_key(template: &str, event: &Event) -> String {
    let mut rendered = String::new();
    let mut rest = template;
    while let Some((prefix, fields)) = rest.split_once('{') {
        let Some((key, tail)) = fields.split_once('}') else {
            break;
        };
        rendered.push_str(prefix);
        let value = match key {
            "event" | "event_type" => Some(event.event_type.clone()),
            "route" | "route_name" => Some(event.route.clone()),
            _ => key
                .split('.')
                .try_fold(&event.payload, |item, k| item.get(k))
                .filter(|v| !v.is_null())
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string())
                }),
        };
        rendered.push_str(&value.unwrap_or_else(|| format!("{{{key}}}")));
        rest = tail;
    }
    rendered.push_str(rest);
    rendered
}

crate::hermes_cli::config::readers! {
    RouteConfig {
        toolsets,
        profile,
        signature,
        deliver => "log",
        deliver_extra => {},
        mirror_to_session,
        enabled => true,
        events => [],
        script,
        deliver_only,
        prompt => "",
        skills => [],
        cron_job,
        coalesce,
        batch,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct WebhookDeliveryIdentity {
        profile: String,
        route: String,
        delivery_id: String,
    }
}

pub const ORDERED_GH_TOKEN_VARS: &[&str] = &["GH_TOKEN", "GITHUB_TOKEN"];

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(
        value,
        "127.0.0.1" | "localhost" | "::1" | "ip6-localhost" | "ip6-loopback"
    )
}

pub const ORDERED_DELIVERY_ID_HEADERS: &[&str] =
    &["X-GitHub-Delivery", "svix-id", "webhook-id", "X-Request-ID"];

pub fn matches_pre_upgrade_families(value: &str) -> bool {
    matches!(value, "v2" | "github" | "linear" | "gitlab")
}

crate::native::patterns::compiled!(TEMPLATE_KEY_PATTERN, r#"\{([a-zA-Z0-9_.]+)\}"#);

crate::native::patterns::compiled!(REPO_PATTERN, r#"\A(?:[A-Za-z0-9._-]+/[A-Za-z0-9._-]+)\z"#);

crate::native::inputs::fields! {
    Extra {
        chat_id => "",
        message_thread_id,
        pr_number => "",
        rate_limit => 30,
        repo => "",
        routes => {},
        thread_id,
    }
    Payload {
        event_type => "",
        type_field ["type"] => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
        success,
    }
}

pub const DEFAULT_PORT: usize = 8644;
pub const RATE_WINDOW_SECONDS: f64 = 60.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Route {
        cron_job,
        deliver => "log",
        deliver_only,
    }
}

crate::native::inputs::required! {
    Delivery {
        deliver,
    }
    Present {
        github,
        gitlab,
        linear,
        v2,
    }
    RouteConfig {
        cron_job,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    RouteConfig {
        profile ["profile"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Extra {
        message_thread_id_or_thread_id ["message_thread_id", "thread_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Delivery {
        deliver_extra => {},
        mirror,
        profile,
        route || "webhook",
    }
    RouteConfig {
        batch,
        coalesce,
        cron_job,
        deliver => "log",
        enabled => true,
        events => [],
        profile,
        prompt => "",
        script,
        skills => [],
        toolsets,
    }
}

crate::native::inputs::checks! {
    Delivery {
        mirror_is_not_true ["mirror"] ne => true,
    }
    Result {
        has_success ["success"] truthy,
    }
    Route {
        has_cron_job ["cron_job"] truthy,
        has_deliver_only ["deliver_only"] truthy,
    }
    RouteConfig {
        mirror_to_session_is_true ["mirror_to_session"] eq => true,
    }
}
