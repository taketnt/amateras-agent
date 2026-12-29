use super::public::*;
use serde_json::{json, Value};
pub const REPORT_VERSION: u64 = 1;

/// Build a local snapshot. Each optional probe is isolated and supplied by the host.
pub fn read_status_source(
    runtime: &Value,
    pid: u32,
    started: &Value,
    mut read: impl FnMut(&str) -> Option<Value>,
) -> Value {
    let mut source = json!({
        "gateway_running": true,
        "gateway_state": runtime["gateway_state"],
        "gateway_exit_reason": runtime["exit_reason"],
        "gateway_platforms": own_platforms(&runtime["platforms"], pid, started),
    });
    for key in ["version", "memory", "disk"] {
        if let Some(value) = read(key) {
            source[key] = value;
        }
    }
    source
}

pub fn own_platforms(items: &Value, pid: u32, started: &Value) -> Value {
    Value::Object(
        items
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| {
                v.is_object() && v["writer_pid"] == pid && &v["writer_start_time"] == started
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}
pub fn allowlisted_status(s: &Value) -> Value {
    let state = s["gateway_state"].as_str().filter(|x| code(x));
    let mut r = json!({
        "gateway_running": s["gateway_running"] == true,
        "gateway_state": state,
        "gateway_exit_reason": public_exit_reason_for_state(&s["gateway_exit_reason"], state),
        "gateway_platforms": {},
    });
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
        &json!({"v":REPORT_VERSION,"kind":if goodbye{"goodbye"}else{"beat"},"seq":seq,"boot_id":boot_id,"status":status}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_is_scoped_to_the_current_writer_and_probes_are_independent() {
        let runtime = json!({"gateway_state":"running","exit_reason":"old detail","platforms":{
            "slack":{"writer_pid":7,"writer_start_time":2},
            "teams":{"writer_pid":7,"writer_start_time":3},
            "line":{"writer_pid":8,"writer_start_time":2},
            "a2a":{"writer_pid":7}}});
        let mut seen = Vec::new();
        let source = read_status_source(&runtime, 7, &json!(2), |key| {
            seen.push(key.to_string());
            (key == "disk").then(|| json!({"pressure":"ok"}))
        });
        assert_eq!(seen, ["version", "memory", "disk"]);
        assert_eq!(
            source["gateway_platforms"],
            json!({"slack":{"writer_pid":7,"writer_start_time":2}})
        );
        assert_eq!(source["disk"]["pressure"], "ok");
        assert!(source.get("memory").is_none());
        assert_eq!(
            own_platforms(&runtime["platforms"], 7, &Value::Null),
            json!({"a2a":{"writer_pid":7}})
        );
    }

    #[test]
    fn malformed_status_drops_unbounded_and_private_fields() {
        let raw = json!({"version":"../path","gateway_running":1,"gateway_state":"bad name",
            "gateway_exit_reason":"failed to connect to private address","auth":"secret",
            "gateway_platforms":{"a:b:c":{},"p:slack":{"state":"fatal","writer_pid":7,
            "error_code":"down","needs_attention":true,"error_message":"private"},"line":null},
            "disk":{"pressure":"unrecognized"},"memory":{"pressure":"ok","boot_id":"bad/id",
            "system_total_mb":true,"system_available_mb":-5,"last_boot_suspected_oom":1}});
        assert_eq!(
            allowlisted_status(&raw),
            json!({"gateway_running":false,"gateway_state":null,
            "gateway_exit_reason":"network_error","gateway_platforms":{"p:slack":{"state":"fatal","error_code":"down"}},
            "memory":{"pressure":"ok","system_total_mb":null,"system_available_mb":null,
                "boot_id":null,"last_boot_suspected_oom":false}})
        );
    }

    #[test]
    fn stopping_is_a_draining_beat_and_goodbye_keeps_the_snapshot() {
        let raw = json!({"gateway_running":true,"gateway_state":"running","version":"1.2+dev",
            "memory":{"pressure":"critical","system_total_mb":0,"boot_id":"A:b+1"},
            "disk":{"pressure":"elevated","path":"private"}});
        let report = |goodbye, running| {
            serde_json::from_slice::<Value>(
                &build_report(goodbye, 5, "boot", &raw, running).unwrap(),
            )
            .unwrap()
        };
        let beat = report(false, false);
        assert_eq!(beat["status"]["gateway_state"], "draining");
        assert_eq!(beat["status"]["gateway_running"], false);
        assert_eq!(beat["kind"], "beat");
        let bye = report(true, true);
        assert_eq!(bye["kind"], "goodbye");
        assert_eq!(bye["status"]["gateway_state"], "running");
        assert_eq!(bye["status"]["disk"], json!({"pressure":"elevated"}));
        assert_eq!(bye["status"]["memory"]["system_total_mb"], 0);
        assert_eq!(bye["status"]["memory"]["boot_id"], "A:b+1");
    }
}
