//! Metadata probes receive no saved or live credentials. Only exact local routes are eligible.
use super::{
    model_metadata_http::LocalEndpoint,
    model_metadata_memo_keys::{
        endpoint_memo_key, fingerprint, CredentialIdentity, EndpointMemoKey,
    },
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
#[derive(Default, Clone)]
pub struct ProbeAuth {
    headers: BTreeMap<String, String>,
}
pub fn same_endpoint(a: &str, b: &str) -> bool {
    matches!((LocalEndpoint::parse(a),LocalEndpoint::parse(b)),(Ok(x),Ok(y)) if x==y)
}
fn merge_headers(out: &mut ProbeAuth, block: &Value) {
    if let Some(map) = block.as_object() {
        for (name, value) in map {
            let name = name.to_ascii_lowercase();
            if !matches!(name.as_str(), "accept" | "user-agent") {
                continue;
            }
            if let Some(s) = value
                .as_str()
                .filter(|s| s.len() <= 1024 && s.bytes().all(|b| b.is_ascii_graphic() || b == b' '))
            {
                out.headers.insert(name, s.into());
            }
        }
    }
}
pub fn configured_auth(cfg: &Value, base_url: &str) -> Option<ProbeAuth> {
    LocalEndpoint::parse(base_url).ok()?;
    let mut auth = ProbeAuth::default();
    let mut matched = false;
    let model = &cfg["model"];
    if model["base_url"]
        .as_str()
        .is_some_and(|url| same_endpoint(url, base_url))
    {
        matched = true;
        merge_headers(&mut auth, &model["default_headers"]);
        merge_headers(&mut auth, &model["extra_headers"]);
    }
    for p in cfg["providers"]
        .as_object()
        .into_iter()
        .flat_map(|map| map.values())
        .chain(cfg["custom_providers"].as_array().into_iter().flatten())
    {
        if p["base_url"]
            .as_str()
            .is_some_and(|url| same_endpoint(url, base_url))
        {
            matched = true;
            merge_headers(&mut auth, &p["extra_headers"]);
        }
    }
    matched.then_some(auth)
}
pub fn probe_headers(auth: &ProbeAuth) -> &BTreeMap<String, String> {
    &auth.headers
}
pub fn probe_memo_key(
    endpoint: &LocalEndpoint,
    identity: CredentialIdentity<'_>,
    auth: &ProbeAuth,
) -> EndpointMemoKey {
    let mut key = endpoint_memo_key(&endpoint.normalized(), identity);
    if !auth.headers.is_empty() {
        let encoded = serde_json::to_string(&auth.headers).unwrap_or_default();
        key.1.push_str("|h:");
        key.1.push_str(&fingerprint(&encoded));
    }
    key
}
#[derive(Default)]
pub struct ProbeCache {
    entries: BTreeMap<(String, String), (Instant, u64, ProbeAuth)>,
}
impl ProbeCache {
    pub fn resolve(
        &mut self,
        home: &str,
        url: &str,
        version: u64,
        cfg: &Value,
    ) -> Option<ProbeAuth> {
        let slot = (home.into(), LocalEndpoint::parse(url).ok()?.normalized());
        if let Some((stamp, v, hit)) = self.entries.get(&slot) {
            if *v == version && stamp.elapsed() < Duration::from_secs(60) {
                return Some(hit.clone());
            }
        }
        self.entries.remove(&slot);
        let result = configured_auth(cfg, url)?;
        if self.entries.len() >= 64 {
            if let Some(k) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.0)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&k);
            }
        }
        self.entries
            .insert(slot, (Instant::now(), version, result.clone()));
        Some(result)
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        model,
    }
}
