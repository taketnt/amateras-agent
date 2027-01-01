//! Local capability snapshots. No account, credential, pricing or network access.
use serde_json::{json, Value};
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

pub fn persistent_turn_budget(value: &Value) -> Option<Value> {
    let instructions = value["instructions"].as_str()?;
    let template = value["deadline_template"].as_str()?;
    let seconds = value["budget_seconds"].as_u64()?;
    let refresh = value["refresh_interval_seconds"]
        .as_u64()
        .filter(|v| *v > 0);
    Some(json!({
        "instructions":instructions,
        "deadline_template":template,
        "budget_seconds":seconds,
        "refresh_interval_seconds":refresh
    }))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PersistentMessages {
    /// None means absent. Some("") explicitly disables the default.
    pub instructions: Option<String>,
    pub turn_budget: Option<Value>,
}

pub fn advertised_persistent_messages(entry: &Value) -> PersistentMessages {
    let messages = &entry["model_messages"];
    PersistentMessages {
        instructions: messages["persistent_instructions"]
            .as_str()
            .map(str::to_owned),
        turn_budget: persistent_turn_budget(&messages["persistent_turn_budget"]),
    }
}

fn slug(model: &str) -> String {
    let id = model
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    id.strip_suffix("-900k").unwrap_or(&id).to_string()
}

#[derive(Default)]
struct ScopedCatalog {
    fetched_at: u64,
    levels: BTreeMap<String, BTreeSet<String>>,
    messages: BTreeMap<String, PersistentMessages>,
}

/// Each host-assigned scope identifies one account and endpoint. Never use
/// a credential, header or access token as a cache key.
#[derive(Default)]
pub struct PersistentCatalogs(BTreeMap<u64, ScopedCatalog>);

impl PersistentCatalogs {
    pub fn remember_catalog(&mut self, scope: u64, entries: &[Value], now: u64) {
        let mut record = ScopedCatalog {
            fetched_at: now,
            ..Default::default()
        };
        for entry in entries {
            let Some(name) = entry["slug"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if let Some(levels) = advertised_reasoning_levels(entry) {
                record.levels.insert(name.into(), levels);
            }
            record
                .messages
                .insert(name.into(), advertised_persistent_messages(entry));
        }
        if self.0.len() >= MAX_CATALOGS && !self.0.contains_key(&scope) {
            if let Some((&oldest, _)) = self.0.iter().min_by_key(|(_, v)| v.fetched_at) {
                self.0.remove(&oldest);
            }
        }
        self.0.insert(scope, record);
    }

    fn fresh(&self, scope: u64, now: u64) -> Option<&ScopedCatalog> {
        let record = self.0.get(&scope)?;
        (now.checked_sub(record.fetched_at)? < CATALOG_TTL).then_some(record)
    }

    pub fn account_offers_persistent(&self, scope: u64, model: &str, now: u64) -> Option<bool> {
        self.fresh(scope, now)?
            .levels
            .get(&slug(model))
            .map(|levels| levels.contains("persistent"))
    }

    pub fn persistent_messages_for_model(
        &self,
        scope: u64,
        model: &str,
        now: u64,
    ) -> Option<&PersistentMessages> {
        self.fresh(scope, now)?.messages.get(&slug(model))
    }
}

pub fn matches_persistent_route_providers(value: &str) -> bool {
    matches!(
        value,
        "" | "custom" | "openai" | "openai-api" | "openai-codex"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        additional_speed_tiers,
        api_mode,
        available_access_programs,
        base_url,
        model_messages,
        service_tiers,
        slug,
        supported_reasoning_levels,
    }
    Item {
        effort,
        id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Overrides {
        extra_body || {},
        service_tier,
    }
    Value {
        budget_seconds,
        deadline_template,
        instructions,
        refresh_interval_seconds,
    }
}

crate::native::inputs::required! {
    Entry {
        slug,
    }
    Item {
        effort,
        id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Levels {
        persistent ["persistent"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ExtraBody {
        access_programs || {},
    }
    Messages {
        persistent_instructions,
        persistent_turn_budget,
    }
    Programs {
        cyber,
    }
}

crate::native::inputs::edits! {
    Overrides {
        pop_service_tier remove ["service_tier"] => null,
    }
}

crate::native::inputs::assign! {
    ExtraBody {
        set_access_programs ["access_programs"],
    }
    Overrides {
        set_extra_body ["extra_body"],
        set_service_tier ["service_tier"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = "gpt-6.3-astra";
    #[test]
    fn account_metadata_is_scoped_and_expires_without_refresh() {
        let mut catalogs = PersistentCatalogs::default();
        let entries = [json!({
            "slug":MODEL,
            "supported_reasoning_levels":["high",{"effort":" Persistent "}],
            "model_messages":{
                "persistent_instructions":"",
                "persistent_turn_budget":{
                    "instructions":"i","deadline_template":"d","budget_seconds":0,
                    "refresh_interval_seconds":0
                }
            }
        })];
        catalogs.remember_catalog(1, &entries, 10);
        let variant = "vendor/gpt-6.3-astra-900k";
        assert_eq!(
            catalogs.account_offers_persistent(1, variant, 3609),
            Some(true)
        );
        assert_eq!(catalogs.account_offers_persistent(2, variant, 10), None);
        assert_eq!(catalogs.account_offers_persistent(1, variant, 3610), None);
        let meta = catalogs
            .persistent_messages_for_model(1, variant, 10)
            .unwrap();
        assert_eq!(meta.instructions.as_deref(), Some(""));
        assert!(meta.turn_budget.as_ref().unwrap()["refresh_interval_seconds"].is_null());
        catalogs.remember_catalog(
            1,
            &[json!({"slug":MODEL,"supported_reasoning_levels":[]})],
            11,
        );
        assert_eq!(
            catalogs.account_offers_persistent(1, MODEL, 11),
            Some(false)
        );
    }

    #[test]
    fn malformed_metadata_is_unknown_and_sets_no_deadline() {
        assert!(advertised_reasoning_levels(&json!({
            "supported_reasoning_levels":["persistent", false]
        }))
        .is_none());
        for value in [json!(-1), json!(true), json!(0.5), json!("60")] {
            assert!(persistent_turn_budget(&json!({
                "instructions":"i","deadline_template":"t","budget_seconds":value
            }))
            .is_none());
        }
    }
}
