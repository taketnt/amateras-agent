//! The host keeps the material. Pool entries contain only scheduling metadata.
use crate::agent::{
    credential_pool_errors::{bench_kind, next_strike, ttl, Kind},
    credential_pool_model_cooldowns::Cooldowns,
    credential_pool_timestamps::absolute,
};
use serde_json::{json, Value};
#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub source: String,
    pub label: String,
    pub endpoint: String,
    pub priority: u64,
    pub count: u64,
    pub ready: bool,
    pub dead: bool,
    pub exhausted: bool,
    pub status_at: Option<f64>,
    pub reset: Option<f64>,
    pub status: u16,
    pub kind: Option<Kind>,
    pub strikes: u32,
    pub last_strike: Option<f64>,
    pub models: Cooldowns,
    pub billing: bool,
    pub unverified: bool,
    pub cleared: Option<f64>,
}
impl Entry {
    pub fn load(row: &Value, available: bool) -> Result<Self, &'static str> {
        let read = |k: &str| row[k].as_str().unwrap_or_default().trim().to_owned();
        let id = read("id");
        let source = read("source");
        if id.is_empty() || source.is_empty() || id.len() > 512 || id.chars().any(char::is_control)
        {
            return Err("invalid credential identity");
        }
        let mut models = Cooldowns::default();
        models.merge(row);
        let last = read("last_status");
        if !matches!(last.as_str(), "ok" | "dead" | "exhausted" | "") {
            return Err("bad credential state");
        }
        Ok(Self {
            id,
            source,
            label: read("label"),
            endpoint: read("base_url"),
            priority: row["priority"].as_u64().unwrap_or_default(),
            count: row["request_count"].as_u64().unwrap_or_default(),
            ready: available,
            dead: last == "dead",
            exhausted: last == "exhausted",
            status_at: absolute(&row["last_status_at"]),
            reset: absolute(&row["last_error_reset_at"]),
            status: row["last_error_code"]
                .as_u64()
                .and_then(|n| n.try_into().ok())
                .unwrap_or_default(),
            kind: Kind::parse(&read("cooldown_kind")),
            strikes: row["transient_strikes"]
                .as_u64()
                .unwrap_or_default()
                .min(u32::MAX as u64) as u32,
            last_strike: absolute(&row["transient_at"]),
            models,
            billing: row["failure_reason"] == "billing",
            unverified: row["failure_reason"] == "billing_unverified",
            cleared: absolute(&row["status_cleared_at"]),
        })
    }
    pub fn exhausted_until(&self, sole: bool) -> Option<f64> {
        if !self.exhausted {
            return None;
        }
        self.reset.or_else(|| {
            Some(
                self.status_at?
                    + ttl(
                        self.status,
                        if self.billing {
                            "billing"
                        } else if self.unverified {
                            "billing_unverified"
                        } else {
                            ""
                        },
                        self.kind,
                        self.strikes,
                        sole,
                    ),
            )
        })
    }
    pub fn fail(&mut self, status: u16, reason: &str, ctx: &Value, now: f64) {
        self.exhausted = true;
        self.status_at = Some(now);
        self.status = status;
        self.billing = reason == "billing";
        self.unverified = reason == "billing_unverified";
        self.kind = bench_kind(status, reason, ctx);
        self.reset = if self.kind == Some(Kind::Window) {
            absolute(&ctx["reset_at"])
        } else {
            None
        };
        if self.kind == Some(Kind::Transient) {
            self.strikes = next_strike(self.last_strike, self.strikes, now);
            self.last_strike = Some(now)
        }
    }
    pub fn status_snapshot(&self, now: f64) -> Value {
        let mut v = self.models.snapshot(now);
        let fields = json!({"id":self.id,"source":self.source,"priority":self.priority,"request_count":self.count,"last_status":if self.dead{"dead"}else if self.exhausted{"exhausted"}else{"ok"},"last_status_at":self.status_at,"last_error_code":self.status,"last_error_reset_at":self.reset,"status_cleared_at":self.cleared,"cooldown_kind":self.kind.map(Kind::word),"transient_strikes":self.strikes,"transient_at":self.last_strike,"failure_reason":if self.billing{"billing"}else if self.unverified{"billing_unverified"}else{""}});
        if let (Value::Object(map), Value::Object(other)) = (&mut v, fields) {
            map.extend(other)
        }
        v
    }
}

pub fn matches_extra_keys(value: &str) -> bool {
    matches!(
        value,
        "token_type"
            | "scope"
            | "client_id"
            | "portal_base_url"
            | "obtained_at"
            | "expires_in"
            | "agent_key_id"
            | "agent_key_expires_in"
            | "agent_key_reused"
            | "agent_key_obtained_at"
            | "tls"
            | "secret_source"
            | "secret_fingerprint"
            | "claude_owner_fp"
            | "auth_method"
            | "account_tier"
            | "anon_token"
            | "user_id"
            | "org_id"
            | "failure_reason"
            | "cooldown_kind"
            | "transient_strikes"
            | "transient_at"
    )
}
