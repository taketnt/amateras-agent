//! A mandatory reasoning floor is advisory. Only explicit approval can change a request.
use super::auxiliary_openai_url::parse_endpoint;
use serde_json::{json, Value};
use std::collections::HashSet;

pub const REASONING_FLOOR_EFFORT: &str = "low";
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReasoningApproval {
    Denied,
    Approved,
}

fn off(v: &Value) -> bool {
    v == false
        || v == 0
        || v.as_str().is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "none" | "off" | "disabled" | "false" | "0"
            )
        })
}

fn floor() -> Value {
    json!({"enabled":true,"effort":REASONING_FLOOR_EFFORT})
}

pub fn floor_reasoning_config(config: &Value, approval: ReasoningApproval) -> Value {
    if approval == ReasoningApproval::Approved && config["enabled"] == false {
        floor()
    } else {
        config.clone()
    }
}

pub fn with_reasoning_floor(kwargs: &Value, approval: ReasoningApproval) -> Option<Value> {
    if approval != ReasoningApproval::Approved || !kwargs.is_object() {
        return None;
    }
    let mut retry = kwargs.clone();
    if off(&kwargs["reasoning_effort"]) {
        retry["reasoning_effort"] = Value::from(REASONING_FLOOR_EFFORT);
    }
    if kwargs["_reasoning_config"]["enabled"] == false {
        retry["_reasoning_config"] = floor();
    }
    let nested = &kwargs["extra_body"]["reasoning"];
    if nested["enabled"] == false || off(&nested["effort"]) {
        retry["extra_body"]["reasoning"] = floor();
    }
    (&retry != kwargs).then_some(retry)
}

#[derive(Default)]
pub struct ReasoningFloors {
    routes: HashSet<(String, String)>,
}

fn key(provider: &str, url: &str, model: &str) -> Option<(String, String)> {
    let id = if url.is_empty() {
        provider.trim().to_ascii_lowercase()
    } else {
        parse_endpoint(url)?.netloc
    };
    (!id.is_empty()).then(|| (id, model.to_owned()))
}

impl ReasoningFloors {
    pub fn remember_reasoning_floor(&mut self, provider: &str, url: &str, model: &str) {
        if let Some(id) = key(provider, url, model) {
            self.routes.insert(id);
        }
    }

    pub fn known_reasoning_floor(
        &self,
        provider: &str,
        url: &str,
        model: &str,
        local_caps: &Value,
    ) -> bool {
        key(provider, url, model).is_some_and(|id| self.routes.contains(&id))
            || local_caps["mandatory"] == true
    }
}

crate::hermes_cli::config::readers! {
    ReasoningConfig {
        enabled,
    }
}

crate::native::inputs::fields! {
    RejectedKwargs {
        model || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Caps {
        mandatory,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ExtraBody {
        reasoning,
    }
    Reasoning {
        effort => "",
    }
    ReasoningConfig {
        enabled,
    }
    Retry {
        extra_body,
        reasoning_config ["_reasoning_config"],
        reasoning_effort => "",
    }
}

crate::native::inputs::assign! {
    Retry {
        set_extra_body ["extra_body"],
        set_reasoning_config ["_reasoning_config"],
        set_reasoning_effort ["reasoning_effort"],
    }
}

crate::native::inputs::checks! {
    ReasoningConfig {
        enabled_is_false ["enabled"] eq => false,
    }
}

crate::native::inputs::normalized! {
    Reasoning {
        effort_strip_lower ["effort"] trim_lower true false => "",
    }
    Retry {
        reasoning_effort_strip_lower ["reasoning_effort"] trim_lower true false => "",
    }
}
