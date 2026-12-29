//! Profile-specific views of shared ingress status.
use super::status::{pid_from_record, profile_platforms_from_multiplexer};
use serde_json::{json, Value};
pub fn local_liveness_pid(liveness: &Value) -> Option<u32> {
    if liveness["source"] == "health" {
        None
    } else {
        pid_from_record(liveness)
    }
}
pub fn served_profile_runtime(
    profile: &str,
    own_live: bool,
    served: Option<(u32, &Value)>,
    gateway_pid: Option<u32>,
) -> Option<Value> {
    let (pid, runtime) = served?;
    if own_live
        || gateway_pid.is_some_and(|n| n != pid)
        || runtime.as_object().is_none_or(|m| m.is_empty())
    {
        return None;
    }
    let mut result = runtime.clone();
    result["platforms"] = profile_platforms_from_multiplexer(
        runtime,
        if profile.is_empty() {
            "default"
        } else {
            profile
        },
    );
    Some(result)
}
pub fn served_profile_mirror_platforms(runtime: &Value, profile: &str) -> Value {
    let mut out = json!({});
    if profile.is_empty()
        || profile == "default"
        || matches!(profile, "." | "..")
        || !profile
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return out;
    }
    for (name, path) in [
        ("api_server", "/v1"),
        ("webhook", "/webhooks/<route>"),
        ("relay", ""),
    ] {
        let Some(mut entry) = runtime["platforms"][name].as_object().cloned() else {
            continue;
        };
        if name != "relay"
            && !matches!(
                entry.get("state").and_then(Value::as_str),
                Some("connected" | "connecting" | "retrying")
            )
        {
            continue;
        }
        let url = entry.remove("listener_base").and_then(|v| {
            v.as_str()
                .filter(|b| !b.is_empty())
                .map(|b| format!("{b}/p/{profile}{path}"))
        });
        entry.insert("ingress_url".into(), json!(url));
        entry.insert("mirrored_from".into(), json!("default"));
        out[name] = Value::Object(entry);
    }
    out
}
