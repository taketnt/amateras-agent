//! Local capability snapshots. No account, credential, pricing or network access.
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
pub const CATALOG_TTL: u64 = 3600;
pub const MAX_CATALOGS: usize = 128;
pub fn advertised_tiers(entry: &Value) -> Option<BTreeSet<String>> {
    let tiers = entry["service_tiers"].as_array();
    if let Some(items) = tiers.filter(|v| !v.is_empty()) {
        return items
            .iter()
            .map(|v| v["id"].as_str().map(String::from))
            .collect();
    }
    if let Some(speeds) = entry["additional_speed_tiers"]
        .as_array()
        .filter(|v| v.iter().all(Value::is_string))
    {
        return Some(
            speeds
                .iter()
                .filter_map(Value::as_str)
                .map(|s| if s == "fast" { "priority" } else { s })
                .map(String::from)
                .collect(),
        );
    }
    tiers.map(|_| BTreeSet::new())
}
pub fn advertised_reasoning_levels(entry: &Value) -> Option<BTreeSet<String>> {
    entry["supported_reasoning_levels"]
        .as_array()?
        .iter()
        .map(|v| {
            v.as_str()
                .or_else(|| v["effort"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase)
        })
        .collect()
}
#[derive(Clone, Debug)]
pub struct Budget {
    pub instructions: String,
    pub deadline_template: String,
    pub budget_seconds: u64,
    pub refresh_interval_seconds: Option<u64>,
}
impl Budget {
    pub fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            instructions: value["instructions"].as_str()?.into(),
            deadline_template: value["deadline_template"].as_str()?.into(),
            budget_seconds: value["budget_seconds"].as_u64()?,
            refresh_interval_seconds: value["refresh_interval_seconds"]
                .as_u64()
                .filter(|n| *n > 0),
        })
    }
}
#[derive(Clone, Debug)]
pub struct Capabilities {
    pub tiers: Option<BTreeSet<String>>,
    pub efforts: Option<BTreeSet<String>>,
    pub persistent_instructions: Option<String>,
    pub budget: Option<Budget>,
}
impl Capabilities {
    pub fn parse(row: &Value) -> Self {
        let messages = &row["model_messages"];
        Self {
            tiers: advertised_tiers(row),
            efforts: advertised_reasoning_levels(row),
            persistent_instructions: messages["persistent_instructions"]
                .as_str()
                .map(String::from),
            budget: Budget::parse(&messages["persistent_turn_budget"]),
        }
    }
    pub fn supports_persistent(&self) -> bool {
        self.efforts
            .as_ref()
            .is_some_and(|a| a.contains("persistent"))
    }
}
/// Keys are local profile IDs and model names. Raw catalog payloads are discarded.
#[derive(Default)]
pub struct Catalog {
    entries: BTreeMap<(String, String), (u64, Capabilities)>,
}
impl Catalog {
    pub fn remember_catalog(&mut self, profile: &str, model: &str, row: &Value, now: u64) {
        if profile.trim().is_empty() || model.trim().is_empty() || !row.is_object() {
            return;
        }
        self.entries.insert(
            (profile.into(), model.into()),
            (now, Capabilities::parse(row)),
        );
        if self.entries.len() > MAX_CATALOGS {
            if let Some(key) = self
                .entries
                .iter()
                .min_by_key(|(_, r)| r.0)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&key);
            }
        }
    }
    pub fn fresh_catalog(&self, profile: &str, model: &str, now: u64) -> Option<&Capabilities> {
        let (at, row) = self.entries.get(&(profile.into(), model.into()))?;
        (now.checked_sub(*at)? < CATALOG_TTL).then_some(row)
    }
}
pub fn negotiate_request_tier<'a>(
    requested: &'a str,
    available: Option<&BTreeSet<String>>,
) -> Option<&'a str> {
    if requested.is_empty() || requested == "default" {
        return None;
    }
    if !matches!(requested, "ultrafast" | "priority") {
        return Some(requested);
    }
    let Some(available) = available else {
        return Some(requested);
    };
    if available.contains(requested) {
        Some(requested)
    } else if requested == "ultrafast" && available.contains("priority") {
        Some("priority")
    } else {
        None
    }
}
