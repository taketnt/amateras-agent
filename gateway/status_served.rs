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

#[test]
fn local_owner_wins_and_mirrors_follow_listener_state() {
    assert_eq!(
        local_liveness_pid(&json!({"source":"health","pid":9})),
        None
    );
    assert_eq!(
        local_liveness_pid(&json!({"source":"lock","pid":9})),
        Some(9)
    );
    let record = json!({"platforms":{"api_server":{"state":"connected","listener_base":"http://localhost"},"webhook":{"state":"fatal"},"relay":{"state":"fatal"},"p:slack":{"state":"running"},"q:teams":{}}});
    let served = Some((9, &record));
    assert!(served_profile_runtime("p", true, served, None).is_none());
    assert!(served_profile_runtime("p", false, served, Some(8)).is_none());
    assert!(served_profile_runtime("p", false, Some((9, &json!({}))), None).is_none());
    let projection = served_profile_runtime("p", false, served, Some(9)).unwrap();
    assert_eq!(
        projection["platforms"],
        json!({"api_server":{"state":"connected","mirrored_from":"default","ingress_url":"http://localhost/p/p/v1"},"relay":{"state":"fatal","mirrored_from":"default","ingress_url":null},"slack":{"state":"running"}})
    );
    assert_eq!(
        served_profile_mirror_platforms(&record, "default"),
        json!({})
    );
    assert!(record["platforms"]["api_server"]
        .get("listener_base")
        .is_some());
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        listener_base,
        state,
    }
}
