use super::{side_question::trim_snapshot_for_fork, side_question_lease::Grants};
use serde_json::{json, Value};
pub fn has_server_side_tools(request: &Value) -> bool {
    for layer in [request, &request["extra_body"]] {
        if layer.get("web_search_options").is_some() {
            return true;
        }
        for key in ["tools", "plugins"] {
            let Some(value) = layer.get(key) else {
                continue;
            };
            let Some(items) = value.as_array() else {
                return true;
            };
            for item in items {
                if key == "plugins" {
                    if item["id"] != "pareto-router" {
                        return true;
                    }
                } else if !matches!(item["type"].as_str(), Some("function" | "custom")) {
                    return true;
                }
            }
        }
    }
    false
}
pub struct Capture<'a> {
    pub home: &'a str,
    pub turn: &'a str,
    pub history: &'a [Value],
}
impl Capture<'_> {
    pub fn text_only(
        &self,
        grants: &mut Grants,
        token: &str,
        prompt: &str,
        now: u64,
        request: &Value,
    ) -> Result<Value, &'static str> {
        grants.take(token, self.home, self.turn, prompt, now)?;
        if !request.is_object() || has_server_side_tools(request) {
            return Err("unsupported request");
        }
        let mut messages = trim_snapshot_for_fork(self.history).to_vec();
        messages.push(json!({"role":"user","content":prompt}));
        let mut body = json!({"messages":messages});
        for key in [
            "model",
            "temperature",
            "max_tokens",
            "max_completion_tokens",
        ] {
            if let Some(value) = request.get(key) {
                body[key] = value.clone()
            }
        }
        Ok(body)
    }
}

pub fn matches_configuration_update_families(value: &str) -> bool {
    matches!(value, "gpt-6")
}

pub fn matches_at_most_low(value: &str) -> bool {
    matches!(value, "none" | "minimal" | "low")
}

crate::native::inputs::fields! {
    ApiKwargs {
        extra_body,
        input,
        messages,
        model,
        plugins,
        reasoning,
        tools,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Tool {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Tool {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ApiKwargs {
        web_search_options ["web_search_options"],
    }
    ExtraBody {
        web_search_options ["web_search_options"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ExtraBody {
        plugins,
        tools,
    }
    Reasoning {
        effort || "",
    }
    Tail {
        content,
    }
}

crate::native::inputs::edits! {
    Part {
        pop_cache_control remove ["cache_control"] => null,
    }
    Tail {
        pop_cache_control remove ["cache_control"] => null,
    }
}

crate::native::inputs::normalized! {
    Reasoning {
        effort_lower ["effort"] lower true true => "",
    }
}
