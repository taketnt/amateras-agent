use super::model_host::ModelHost;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
pub struct GatedModelHost<'a> {
    inner: &'a dyn ModelHost,
    active: &'a dyn Fn() -> bool,
}
impl<'a> GatedModelHost<'a> {
    pub fn new(inner: &'a dyn ModelHost, active: &'a dyn Fn() -> bool) -> Self {
        Self { inner, active }
    }
    fn guard(&self) -> Result<&dyn ModelHost, &'static str> {
        if !(self.active)() {
            return Err("model services require an active provider call");
        }
        Ok(self.inner)
    }
}
impl ModelHost for GatedModelHost<'_> {
    fn login_dir(&self) -> Result<PathBuf, &'static str> {
        self.guard()?.login_dir()
    }
    fn cli_prefix(&self) -> Result<String, &'static str> {
        self.guard()?.cli_prefix()
    }
    fn owner_setting(&self, k: &str) -> Result<Vec<Value>, &'static str> {
        self.guard()?.owner_setting(k)
    }
    fn process_env(&self, keep: &[String]) -> Result<BTreeMap<String, String>, &'static str> {
        self.guard()?.process_env(keep)
    }
}
#[derive(Clone)]
pub struct ProviderProfile {
    pub name: String,
    pub external_process: bool,
    pub public_metadata: Value,
}
pub type ModelFactory<'a> = dyn Fn(&dyn ModelHost) -> Result<ProviderProfile, &'static str> + 'a;
pub fn publish_profiles(
    declaration: &Value,
    profiles: &[ProviderProfile],
    factories: &[&ModelFactory<'_>],
    host: Option<&dyn ModelHost>,
    allowed: impl Fn(&ProviderProfile) -> bool,
    mut publish: impl FnMut(ProviderProfile),
) -> Result<usize, &'static str> {
    if declaration.is_null() {
        return Ok(0);
    }
    if !declaration.is_object() {
        return Err("invalid model declaration");
    }
    for name in [
        "tools",
        "subscriptions",
        "wrappers",
        "platforms",
        "endpoints",
        "blueprints",
        "surfaces",
        "extensions",
        "initializer",
        "memory_factory",
        "provider_factories",
        "speech_factories",
    ] {
        let absent = match &declaration[name] {
            Value::Null | Value::Bool(false) => true,
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => false,
        };
        if !absent {
            return Err("model packages may declare only model profiles");
        }
    }
    let mut staged = profiles.to_vec();
    if !factories.is_empty() {
        let inactive = || false;
        let gate = GatedModelHost::new(host.ok_or("provider package required")?, &inactive);
        for f in factories {
            staged.push(f(&gate)?);
        }
    }
    let mut seen = BTreeSet::new();
    for p in &staged {
        if p.external_process && host.is_none() {
            return Err("external process requires a scoped model host");
        }
        if p.name.trim().is_empty() || !seen.insert(p.name.clone()) {
            return Err("empty or duplicate provider name");
        }
        if !allowed(p) || crate::tools::mcp::transport::sensitive_arguments(&p.public_metadata) {
            return Err("provider not permitted");
        }
    }
    let n = staged.len();
    for p in staged {
        publish(p);
    }
    Ok(n)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn duplicate_does_not_publish() {
        let p = ProviderProfile {
            name: "test".into(),
            external_process: false,
            public_metadata: Value::Null,
        };
        assert!(publish_profiles(
            &json!({}),
            &[p.clone(), p],
            &[],
            None,
            |_| true,
            |_| panic!("unexpected publication")
        )
        .is_err());
    }
}
