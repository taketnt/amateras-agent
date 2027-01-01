//! Tier selection uses only the host's pre-authorized route capabilities.
use serde_json::{json, Value};
pub fn without_service_tier(overrides: &Value) -> Value {
    let mut obj = overrides.as_object().cloned().unwrap_or_default();
    for k in ["service_tier", "speed"] {
        obj.remove(k);
    }
    if let Some(sub) = obj.get_mut("extra_body").and_then(Value::as_object_mut) {
        for k in ["service_tier", "speed"] {
            sub.remove(k);
        }
        if sub.is_empty() {
            obj.remove("extra_body");
        }
    }
    Value::Object(obj)
}
pub fn pin_child_service_tier(base: &Value, settings: &Value) -> Value {
    let mut out = without_service_tier(base);
    for k in ["service_tier", "speed"] {
        if let Some(v) = settings[k].as_str() {
            out[k] = json!(v);
        }
        if let Some(v) = settings["extra_body"][k].as_str() {
            if !out["extra_body"].is_object() {
                out["extra_body"] = json!({});
            }
            out["extra_body"][k] = json!(v);
        }
    }
    out
}
pub fn task_service_tier(word: &str, base: &Value, offers: &Value) -> Result<Value, &'static str> {
    let tier = word.trim().to_ascii_lowercase();
    let fast = match tier.as_str() {
        "normal" => json!({}),
        "fast" | "ultrafast" => {
            let settings = pin_child_service_tier(&Value::Null, &offers[&tier]);
            if settings == json!({}) {
                return Err("service tier unavailable for this route");
            }
            settings
        }
        _ => return Err("unknown service tier"),
    };
    Ok(
        json!({"request_overrides":pin_child_service_tier(base,&fast),"service_tier":(tier!="normal").then_some(tier),"task_tier_overrides":fast}),
    )
}

crate::native::inputs::selectors! {
    @module alternatives;
    Creds {
        provider_or_base_url ["provider", "base_url"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cleaned {
        extra_body,
    }
    Creds {
        base_url,
        model,
        provider,
        request_overrides,
        task_tier_overrides,
    }
}

crate::native::inputs::assign! {
    Cleaned {
        set_extra_body ["extra_body"],
    }
}

crate::native::inputs::checks! {
    Creds {
        has_base_url ["base_url"] truthy,
        has_provider ["provider"] truthy,
    }
}
