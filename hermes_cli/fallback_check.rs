//! Fallback diagnostics. A static check never constructs a client.
use super::fallback_config::{describe_dropped_fallback_entries, field, get_fallback_chain, route};
use crate::agent::{
    auxiliary_call_outcome::{embedded_provider_error, error_class},
    auxiliary_openai_url::{loopback, parse_endpoint},
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

#[derive(Default, Clone, Debug)]
pub struct EntryCheck {
    pub provider: String,
    pub model: String,
    pub configured: bool,
    pub auth_ready: bool,
    pub inference_ready: Option<bool>,
    pub latency_ms: Option<u128>,
    pub error_class: String,
}

impl EntryCheck {
    pub fn ready(&self) -> bool {
        self.configured && self.auth_ready && self.inference_ready != Some(false)
    }

    pub fn status(&self) -> &str {
        if !self.ready() {
            &self.error_class
        } else if self.inference_ready == Some(true) {
            "ready"
        } else {
            "ready (static)"
        }
    }
}

fn canonical(model: &str) -> String {
    let model = model.trim().to_lowercase();
    let parts = model.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        ["publishers", owner, "models", rest @ ..]
        | ["projects", _, "locations", _, "publishers", owner, "models", rest @ ..] => {
            format!("{owner}/{}", rest.join("/"))
        }
        _ => model,
    }
}

fn snapshot(suffix: &str) -> bool {
    if suffix.is_empty() || suffix == "-latest" {
        return true;
    }
    let Some(digits) = suffix.strip_prefix('-') else {
        return false;
    };
    if !digits.is_ascii() || digits.len() < 4 || !digits[..4].bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut rest = &digits[4..];
    if rest.is_empty() {
        return true;
    }
    for _ in 0..2 {
        rest = rest.strip_prefix('-').unwrap_or(rest);
        if rest.len() < 2 || !rest[..2].bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        rest = &rest[2..];
    }
    rest.is_empty()
}

pub fn answered_by_requested_model(requested: &str, returned: &str) -> bool {
    if returned.is_empty() {
        return true;
    }
    let wanted = canonical(requested);
    let got = canonical(returned);
    let (mut a, tag) = wanted.split_once(':').unwrap_or((&wanted, ""));
    let (mut b, actual) = got.split_once(':').unwrap_or((&got, ""));
    if !actual.is_empty() && actual != tag {
        return false;
    }
    if !a.contains('/') || !b.contains('/') {
        a = a.rsplit('/').next().unwrap_or_default();
        b = b.rsplit('/').next().unwrap_or_default();
    }
    b.strip_prefix(a).is_some_and(snapshot)
}

pub struct Reply {
    pub body: Value,
    pub openai_compatible: bool,
    pub local: bool,
    pub router_timeout: bool,
}

pub trait DiagnosticHost {
    /// Resolve local metadata without installing plugins or accessing the network.
    /// None means invalid configuration, Some(false) means missing credentials.
    fn credentials_ready(&self, route: &Value) -> Option<bool>;
    fn approve_probe(&mut self, _route: &Value) -> bool {
        false
    }
    /// One explicitly authorized request with retries disabled.
    fn probe_once(
        &mut self,
        _route: &Value,
        _prompt: &str,
        _limit: usize,
        _timeout: Duration,
    ) -> Result<Reply, Value> {
        Err(Value::Null)
    }
}

pub fn check_entry_static(entry: &Value, host: &impl DiagnosticHost) -> EntryCheck {
    let Ok(clean) = route(entry) else {
        return EntryCheck {
            error_class: "config".into(),
            ..Default::default()
        };
    };
    let auth = host.credentials_ready(&clean);
    EntryCheck {
        provider: field(&clean, "provider").to_owned(),
        model: field(&clean, "model").to_owned(),
        configured: auth.is_some(),
        auth_ready: auth == Some(true),
        error_class: match auth {
            None => "config",
            Some(false) => "auth",
            Some(true) => "",
        }
        .into(),
        ..Default::default()
    }
}

fn text_content(content: &Value) -> bool {
    content.as_str().is_some_and(|s| !s.trim().is_empty())
        || content
            .as_array()
            .is_some_and(|items| items.iter().any(|v| !field(v, "text").is_empty()))
}

fn judge(entry: &Value, reply: &Reply) -> Result<(), String> {
    let raw = &reply.body;
    let data = raw.get("data").filter(|d| d.is_object()).unwrap_or(raw);
    let first = &data["choices"][0];
    let model = field(entry, "model");
    let provider = field(entry, "provider");
    for layer in [raw, data, first, &raw["choices"][0]] {
        if let Some(e) = embedded_provider_error(layer) {
            let kind = error_class(&json!({"provider_error":e}), provider, model, 0.0);
            return Err(format!("live_{kind}"));
        }
        if matches!(
            field(layer, "status").to_ascii_lowercase().as_str(),
            "failed" | "cancelled"
        ) {
            return Err("live_response".into());
        }
    }
    let message = &first["message"];
    let content = ["content", "reasoning", "reasoning_content"]
        .iter()
        .any(|k| text_content(&message[*k]));
    let output = data["output"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|r| field(r, "type") == "message" && text_content(&r["content"]))
    });
    if reply.router_timeout
        || field(first, "finish_reason").eq_ignore_ascii_case("error")
        || !(content || (first.is_null() && output))
    {
        return Err("live_response".into());
    }
    let local_or_azure = parse_endpoint(field(entry, "base_url")).is_some_and(|e| {
        let host = format!(".{}.", e.host);
        loopback(&e.host)
            || [
                ".openai.azure.",
                ".services.ai.azure.",
                ".cognitiveservices.azure.",
            ]
            .iter()
            .any(|label| host.contains(*label))
    });
    let lowered = model.to_ascii_lowercase();
    if reply.openai_compatible
        && !reply.local
        && !local_or_azure
        && provider != "azure-foundry"
        && !lowered.starts_with("arn:")
        && !lowered.starts_with("openrouter/auto")
        && !lowered.contains("@preset/")
        && !answered_by_requested_model(model, field(data, "model"))
    {
        return Err("model_mismatch".into());
    }
    Ok(())
}

pub fn run_checks(chain: &[Value], live: bool, host: &mut impl DiagnosticHost) -> Vec<EntryCheck> {
    let mut checks: Vec<_> = chain
        .iter()
        .map(|row| check_entry_static(row, host))
        .collect();
    if live {
        for (entry, result) in chain.iter().zip(&mut checks) {
            if !result.ready() {
                continue;
            }
            let Ok(clean) = route(entry) else { continue };
            if !host.approve_probe(&clean) {
                result.error_class = "approval_required".into();
                result.inference_ready = Some(false);
                continue;
            }
            let start = Instant::now();
            let reply = host.probe_once(
                &clean,
                "Reply with exactly: OK",
                512,
                Duration::from_secs(30),
            );
            result.latency_ms = Some(start.elapsed().as_millis());
            let verdict = match reply {
                Ok(reply) => judge(&clean, &reply),
                Err(e) => Err(format!(
                    "live_{}",
                    error_class(&e, &result.provider, &result.model, 0.0)
                )),
            };
            result.inference_ready = Some(verdict.is_ok());
            if let Err(kind) = verdict {
                result.error_class = kind;
            }
        }
    }
    checks
}

pub fn cmd_fallback_check(config: &Value, live: bool, host: &mut impl DiagnosticHost) -> Value {
    let checks = run_checks(&get_fallback_chain(config), live, host);
    let results: Vec<_> = checks.iter().map(|r| json!({
        "provider":r.provider,"model":r.model,"configured":r.configured,"auth_ready":r.auth_ready,
        "inference_ready":r.inference_ready,"latency_ms":r.latency_ms,"error_class":r.error_class,
        "ready":r.ready(),"status":r.status()
    })).collect();
    json!({"live":live,"ready":checks.iter().all(EntryCheck::ready),"results":results,
        "dropped_entries":describe_dropped_fallback_entries(config)})
}

pub const ORDERED_NOT_PROBED: &[&str] = &["auto", "moa"];

crate::native::patterns::compiled!(
    VERTEX_PUBLISHER_PATH_PATTERN,
    r#"^(?:projects/[^/]+/locations/[^/]+/)?publishers/([^/]+)/models/"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
        model || "",
        provider || "",
    }
}

pub const LIVE_MAX_TOKENS: usize = 512;
pub const LIVE_TIMEOUT_S: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Runtime {
        api_mode,
        base_url,
        source || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Embedded {
        message,
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim true true => "",
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_evidence_preserves_publisher_and_tag() {
        assert!(answered_by_requested_model(
            "a/m:free",
            "projects/x/locations/y/publishers/a/models/m-2026-01-02"
        ));
        assert!(!answered_by_requested_model("a/m", "b/m"));
        assert!(!answered_by_requested_model("a/m", "m:free"));
        assert!(!answered_by_requested_model("a/m", "m-2026-1"));
    }

    #[test]
    fn live_requires_explicit_per_route_approval() {
        struct Static;
        impl DiagnosticHost for Static {
            fn credentials_ready(&self, _: &Value) -> Option<bool> {
                Some(true)
            }
        }
        let chain = [json!({"provider":"custom","model":"m"})];
        assert_eq!(
            run_checks(&chain, false, &mut Static)[0].status(),
            "ready (static)"
        );
        assert_eq!(
            run_checks(&chain, true, &mut Static)[0].status(),
            "approval_required"
        );
    }
}
