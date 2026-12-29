use super::public::*;
use serde_json::{json, Value};
pub fn own_platforms(items: &Value, pid: u32, started: &Value) -> Value {
    Value::Object(
        items
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| {
                !started.is_null() && v["writer_pid"] == pid && &v["writer_start_time"] == started
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}
pub fn allowlisted_status(s: &Value) -> Value {
    let mut r = json!({"gateway_running":s["gateway_running"]==true,"gateway_state":s["gateway_state"].as_str().filter(|x|code(x)),"gateway_exit_reason":public_exit_reason(&s["gateway_exit_reason"]),"gateway_platforms":{}});
    for (k, v) in s["gateway_platforms"].as_object().into_iter().flatten() {
        if (platform(k) || is_profile_platform_status_key(k)) && v.is_object() {
            let entry = public_platform_entry(v);
            let mut m = json!({});
            for field in ["state", "error_code"] {
                if !entry[field].is_null() {
                    m[field] = entry[field].clone()
                }
            }
            r["gateway_platforms"][k] = m;
        }
    }
    if s["version"].as_str().is_some_and(|x| valid(x, ".+_-")) {
        r["version"] = s["version"].clone()
    }
    for k in ["memory", "disk"] {
        let v = &s[k];
        if matches!(
            v["pressure"].as_str(),
            Some("ok" | "elevated" | "critical" | "unknown")
        ) {
            r[k] = json!({"pressure":v["pressure"]});
            if k == "memory" {
                for field in ["system_total_mb", "system_available_mb"] {
                    r[k][field] = json!(v[field].as_u64())
                }
                r[k]["last_boot_suspected_oom"] = json!(v["last_boot_suspected_oom"] == true);
                r[k]["boot_id"] = json!(v["boot_id"].as_str().filter(|x| valid(x, ".:+_-")));
            }
        }
    }
    r
}
pub fn build_report(
    goodbye: bool,
    seq: u64,
    boot_id: &str,
    source: &Value,
    running: bool,
) -> serde_json::Result<Vec<u8>> {
    let mut status = allowlisted_status(source);
    if !running {
        status["gateway_running"] = json!(false);
        status["gateway_state"] = json!("draining")
    }
    serde_json::to_vec(
        &json!({"v":1,"kind":if goodbye{"goodbye"}else{"beat"},"seq":seq,"boot_id":boot_id,"status":status}),
    )
}
