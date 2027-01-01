//! Host-owned capability memory. Rejections never initiate a retry.
use serde_json::Value;
use std::collections::HashSet;

pub fn route_key(provider: &str, url: &str) -> String {
    let host = url
        .split_once("://")
        .map(|(_, s)| s)
        .or_else(|| url.strip_prefix("//"))
        .and_then(|s| s.split(['/', '?', '#']).next())
        .and_then(|s| s.rsplit('@').next())
        .unwrap_or("");
    if host.is_empty() {
        provider.trim().to_ascii_lowercase()
    } else {
        host.to_ascii_lowercase()
    }
}

pub fn response_format_type(request: &Value) -> Option<&str> {
    let extra = &request["extra_body"]["response_format"];
    let format = if extra.is_null() {
        &request["response_format"]
    } else {
        extra
    };
    format["type"].as_str().filter(|s| !s.is_empty())
}

pub fn is_capability_rejection(error: &str) -> bool {
    let msg = error.to_ascii_lowercase();
    !msg.contains("invalid schema")
        && [
            "unavailable",
            "does not support",
            "doesn't support",
            "not supported",
            "unsupported parameter",
            "unsupported_parameter",
            "unknown parameter",
            "unrecognized request argument",
            "unrecognized parameter",
            "extra inputs are not permitted",
        ]
        .iter()
        .any(|s| msg.contains(*s))
}

#[derive(Default)]
pub struct RejectedRoutes(HashSet<(String, String, String)>);
impl RejectedRoutes {
    pub fn remember_structured_output_rejection(
        &mut self,
        provider: &str,
        url: &str,
        request: &Value,
        error: &str,
    ) -> bool {
        let Some(kind) = response_format_type(request) else {
            return false;
        };
        is_capability_rejection(error)
            && self.0.insert((
                route_key(provider, url),
                request["model"].as_str().unwrap_or("").into(),
                kind.into(),
            ))
    }
    pub fn without_unsupported_response_format(
        &self,
        mut body: Value,
        provider: &str,
        url: &str,
        model: &str,
        unsupported: &[&str],
    ) -> Value {
        if let Some(kind) = body["response_format"]["type"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            if unsupported.contains(&kind)
                || self
                    .0
                    .contains(&(route_key(provider, url), model.into(), kind.into()))
            {
                if let Some(map) = body.as_object_mut() {
                    map.remove("response_format");
                }
            }
        }
        body
    }
}

pub fn without_structured_output_format(request: &Value) -> Option<Value> {
    let mut out = request.clone();
    let map = out.as_object_mut()?;
    let mut changed = map.remove("response_format").is_some_and(|v| !v.is_null());
    if let Some(extra) = map.get_mut("extra_body").and_then(Value::as_object_mut) {
        if extra.remove("response_format").is_some() {
            changed = true;
            if extra.is_empty() {
                map.remove("extra_body");
            }
        }
    }
    changed.then_some(out)
}

crate::native::inputs::fields! {
    RejectedKwargs {
        model || "",
    }
    RequestKwargs {
        extra_body,
        response_format,
    }
    RetryKwargs {
        extra_body,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    ExtraBody {
        response_format ["response_format"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    ExtraBody {
        response_format,
    }
    ResponseFormat {
        type_field ["type"],
    }
}

crate::native::inputs::edits! {
    RetryKwargs {
        pop_extra_body remove ["extra_body"] => null,
        pop_response_format remove ["response_format"] => null,
    }
}

crate::native::inputs::assign! {
    RetryKwargs {
        set_extra_body ["extra_body"],
    }
}
