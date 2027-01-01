//! Platform overrides, legacy progress settings and CLI-local display overlays.
use serde_json::{json, Value};
fn truth(s: &str) -> bool {
    matches!(s, "true" | "1" | "yes" | "on")
}
fn normalise(key: &str, v: &Value) -> Option<Value> {
    if v.is_null() {
        return None;
    }
    let raw = v
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
        .to_lowercase();
    let s = raw.trim();
    let enabled = match v {
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => truth(s) || matches!(s, "raw" | "verbose"),
    };
    Some(match key {
        "tool_progress" | "live_status" => {
            let live = key == "live_status";
            if truth(s) || s == "all" {
                json!(if live { "full" } else { "all" })
            } else if matches!(s, "false" | "0" | "no" | "off") {
                json!("off")
            } else if (live && matches!(s, "verb" | "full"))
                || (!live && matches!(s, "verbose" | "new" | "log"))
            {
                json!(s)
            } else {
                return None;
            }
        }
        "long_running_notifications" if s == "generic" => json!("generic"),
        "suppress_warning_notifications" => json!((v.is_boolean() || v.is_string()) && truth(s)),
        "cleanup_progress" if v.is_string() => json!(truth(&raw)),
        "cleanup_progress"
        | "show_reasoning"
        | "streaming"
        | "interim_assistant_messages"
        | "long_running_notifications"
        | "busy_ack_detail"
        | "busy_steer_ack_enabled"
        | "thinking_progress" => json!(enabled),
        "tool_progress_grouping" => json!(if raw == "separate" {
            "separate"
        } else {
            "accumulate"
        }),
        "reasoning_style" => json!(if matches!(raw.as_str(), "blockquote" | "subtext") {
            raw.as_str()
        } else {
            "code"
        }),
        "tool_preview_length" => json!(v
            .as_i64()
            .or_else(|| v.as_bool().map(i64::from))
            .or_else(|| v.as_f64().map(|n| n as i64))
            .or_else(|| s.parse().ok())
            .unwrap_or(0)),
        _ => v.clone(),
    })
}
pub struct DisplayConfig<'a> {
    pub config: &'a Value,
    pub platform: &'a str,
    pub tier: &'a str,
    pub overrides: &'a Value,
}
impl DisplayConfig<'_> {
    fn configured(&self, key: &str) -> Option<Value> {
        let d = &self.config["display"];
        normalise(key, &d["platforms"][self.platform][key])
            .or_else(|| {
                if key == "tool_progress" {
                    normalise(key, &d["tool_progress_overrides"][self.platform])
                } else {
                    None
                }
            })
            .or_else(|| {
                if key != "streaming" {
                    normalise(key, &d[key])
                } else {
                    None
                }
            })
    }
    pub fn resolve_display_setting(&self, key: &str, fallback: Value) -> Value {
        if let Some(v) = self.configured(key) {
            return v;
        }
        let tier = match self.platform {
            "api_server" => "api",
            "webhook" => "minimal",
            _ => self.tier,
        };
        if !matches!(self.platform, "api_server" | "webhook") && !self.overrides[key].is_null() {
            return self.overrides[key].clone();
        }
        let low = matches!(tier, "low" | "minimal");
        match key {
            "tool_progress" => json!(if low {
                "off"
            } else if tier == "medium" {
                "new"
            } else {
                "all"
            }),
            "tool_preview_length" => json!(if matches!(tier, "low" | "medium" | "high") {
                40
            } else {
                0
            }),
            "streaming" if low => json!(false),
            "interim_assistant_messages" | "long_running_notifications" | "busy_ack_detail" => {
                json!(!low)
            }
            "tool_progress_grouping" => json!("accumulate"),
            "show_reasoning" | "cleanup_progress" | "suppress_warning_notifications" => {
                json!(false)
            }
            "reasoning_style" => json!("code"),
            "busy_steer_ack_enabled" => json!(true),
            "live_status" => json!("full"),
            _ => fallback,
        }
    }
    pub fn resolve_tool_progress(&self, env: Option<&str>) -> (String, bool) {
        let key = "tool_progress";
        let configured = self
            .configured(key)
            .or_else(|| env.and_then(|s| normalise(key, &json!(s))));
        let explicit = configured.is_some();
        let mode = configured.unwrap_or_else(|| self.resolve_display_setting(key, json!("all")));
        (mode.as_str().unwrap_or("all").into(), explicit)
    }
}
pub fn local_display_config(display: &Value) -> Value {
    let mut d = display.as_object().cloned().unwrap_or_default();
    for k in ["show_reasoning", "runtime_footer"] {
        if let Some(mut value) = normalise(k, &display["platforms"]["cli"][k]) {
            if let (Some(base), Some(extra)) = (display[k].as_object(), value.as_object_mut()) {
                for (key, v) in base {
                    extra.entry(key).or_insert_with(|| v.clone());
                }
            }
            d.insert(k.to_owned(), value);
        }
    }
    Value::Object(d)
}

crate::hermes_cli::config::readers! {
    UserConfig {
        display,
    }
    DisplayCfg {
        platforms,
        tool_progress_overrides,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        platforms,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    DisplayCfg {
        platforms,
        tool_progress_overrides,
    }
    UserConfig {
        display,
    }
}
