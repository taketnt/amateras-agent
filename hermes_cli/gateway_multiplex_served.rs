//! Live default gateway state takes precedence over local profile configuration.
use crate::gateway::{
    platform_registry::SUPPORTED,
    status::{pid_from_record, read_json_file},
    status_served::served_profile_mirror_platforms,
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, time::Duration};

pub type Platforms = BTreeMap<String, String>;

pub struct LiveDefault {
    pid: u32,
    runtime: Value,
}

pub(super) fn recorded_name(value: &Value) -> Option<std::borrow::Cow<'_, str>> {
    match value {
        Value::String(name) => Some(name.as_str().into()),
        Value::Number(id) if id.is_u64() => Some(id.to_string().into()),
        _ => None,
    }
}

fn ingress_platform(platform: &str) -> bool {
    SUPPORTED.contains(&platform) || matches!(platform, "webhook" | "relay")
}

fn served(record: &Value) -> Option<Vec<String>> {
    Some(
        record["served_profiles"]
            .as_array()?
            .iter()
            .filter_map(recorded_name)
            .map(std::borrow::Cow::into_owned)
            .collect(),
    )
}

impl LiveDefault {
    /// verify must check process incarnation, command and profile ownership.
    pub fn read(root: &Path, verify: impl FnOnce(&Path, &Value) -> Option<u32>) -> Option<Self> {
        let runtime = read_json_file(&root.join("gateway_state.json"), false).unwrap_or_default();
        let pid = verify(root, &runtime)?;
        if pid == 0 || pid_from_record(&runtime).is_some_and(|recorded| recorded != pid) {
            return None;
        }
        Some(Self { pid, runtime })
    }

    pub fn live_default_gateway_pid(&self) -> u32 {
        self.pid
    }

    pub fn recorded_served_profiles(&self) -> Option<Vec<String>> {
        served(&self.runtime)
    }

    pub fn multiplexer_served_secondaries(&self) -> Vec<String> {
        self.recorded_served_profiles()
            .unwrap_or_default()
            .into_iter()
            .filter(|p| !p.is_empty() && p != "default")
            .collect()
    }

    pub fn served_profile_unserved_platforms(&self, profile: &str) -> Platforms {
        let mut out = Platforms::new();
        if profile.is_empty() {
            return out;
        }
        for (key, entry) in self.runtime["platforms"].as_object().into_iter().flatten() {
            let Some((owner, platform)) = key.split_once(':') else {
                continue;
            };
            if owner == profile
                && ingress_platform(platform)
                && entry["error_code"] == "multiplex_shared_ingress"
            {
                let reason = entry["error_message"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("not served under multiplex");
                out.insert(platform.into(), reason.into());
            }
        }
        out
    }

    pub fn served_profile_ingress_urls(
        &self,
        profile: Option<&str>,
    ) -> BTreeMap<String, Platforms> {
        let mut out = BTreeMap::<String, Platforms>::new();
        let mut add = |owner: &str, platform: &str, entry: &Value| {
            if profile.is_some_and(|p| !p.is_empty() && p != owner)
                || !ingress_platform(platform)
                || matches!(
                    entry["state"].as_str(),
                    Some("fatal" | "disconnected" | "stopped")
                )
            {
                return;
            }
            if let Some(url) = entry["ingress_url"].as_str().filter(|s| !s.is_empty()) {
                out.entry(owner.into())
                    .or_default()
                    .insert(platform.into(), url.into());
            }
        };
        for (key, entry) in self.runtime["platforms"].as_object().into_iter().flatten() {
            if let Some((owner, platform)) = key.split_once(':') {
                add(owner, platform, entry);
            }
        }
        for name in self.multiplexer_served_secondaries() {
            let mirrored = served_profile_mirror_platforms(&self.runtime, &name);
            for (platform, entry) in mirrored.as_object().into_iter().flatten() {
                add(&name, platform, entry);
            }
        }
        out
    }

    pub fn notify_multiplexer_profiles_changed(
        &self,
        timeout: Option<Duration>,
        rescan: impl FnOnce(u32, Duration) -> Option<Value>,
    ) -> Option<Vec<String>> {
        let answer = rescan(self.pid, timeout.unwrap_or(Duration::from_secs(8)))?;
        if answer["multiplex"] == false {
            return None;
        }
        served(&answer)
    }
}

pub fn format_ingress_url_lines(urls: &Platforms, indent: &str) -> Vec<String> {
    urls.iter()
        .map(|(k, v)| format!("{indent}{k}: {v}"))
        .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        error_code,
        error_message || "not served under multiplex",
        ingress_url,
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        multiplex,
        served_profiles,
    }
    Runtime {
        platforms,
        served_profiles || [],
    }
}

crate::native::inputs::required! {
    Entry {
        ingress_url,
    }
}

crate::native::inputs::checks! {
    Answer {
        multiplex_is_false ["multiplex"] eq => false,
    }
    Entry {
        has_ingress_url ["ingress_url"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_and_empty_are_distinct() {
        assert_eq!(served(&json!({})), None);
        assert_eq!(served(&json!({"served_profiles":[]})), Some(vec![]));
    }

    #[test]
    fn mirrors_are_per_profile_and_stopped_routes_are_ignored() {
        let live = LiveDefault {
            pid: 10,
            runtime: json!({"served_profiles":["default","p"],"platforms":{
                "api_server":{"state":"connected","listener_base":"http://localhost"},
                "webhook":{"state":"connected","listener_base":"http://localhost"},
                "p:line":{"ingress_url":"ignored","state":"stopped"},
                "p:teams":{"error_code":"multiplex_shared_ingress"},
                "p:relay":{"error_code":"multiplex_shared_ingress","error_message":"shared"},
                "p:unknown":{"state":"connected","ingress_url":"ignored"},
                "q:line":{"state":"connected","ingress_url":"other"}
            }}),
        };
        let urls = live.served_profile_ingress_urls(None);
        assert_eq!(urls["p"]["api_server"], "http://localhost/p/p/v1");
        assert_eq!(
            urls["p"]["webhook"],
            "http://localhost/p/p/webhooks/<route>"
        );
        assert_eq!(urls["p"].len(), 2);
        assert_eq!(
            live.served_profile_unserved_platforms("p")["relay"],
            "shared"
        );
        assert_eq!(live.served_profile_unserved_platforms("p").len(), 2);
        assert_eq!(live.served_profile_ingress_urls(Some("p")).len(), 1);
        assert_eq!(
            format_ingress_url_lines(&urls["p"], "")[0],
            "api_server: http://localhost/p/p/v1"
        );
        assert!(live
            .notify_multiplexer_profiles_changed(None, |_, _| {
                Some(json!({"multiplex":false,"served_profiles":[]}))
            })
            .is_none());
    }
}
