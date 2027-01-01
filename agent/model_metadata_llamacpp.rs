//! llama.cpp metadata requests never opt into loading a model.
use super::model_metadata_http::{get, LocalEndpoint, Response};
use serde_json::{json, Value};
use std::{io, time::Duration};

fn quote(model: &str) -> String {
    let mut result = String::new();
    for b in model.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            result.push(b as char);
        } else {
            result.push_str(&format!("%{b:02X}"));
        }
    }
    result
}
fn read(endpoint: &LocalEndpoint, path: &str) -> io::Result<Response> {
    get(endpoint, path, Duration::from_secs(5))
}
fn context(body: &Value) -> Option<u64> {
    body["default_generation_settings"]["n_ctx"]
        .as_u64()
        .filter(|n| *n > 0)
}
pub fn launch_ctx_from_args(args: &Value, trained: Option<u64>) -> Option<u64> {
    let mut next = false;
    for arg in args.as_array()? {
        let raw = arg
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| arg.to_string());
        for value in raw.splitn(2, '=') {
            if next && value.bytes().all(|b| b.is_ascii_digit()) {
                if let Some(n) = value.parse::<u64>().ok().filter(|n| *n > 0) {
                    return Some(n.min(trained.filter(|v| *v > 0).unwrap_or(n)));
                }
            }
            next = matches!(value, "--ctx-size" | "-c");
        }
    }
    None
}
pub fn router_launch_ctx(endpoint: &LocalEndpoint, model: &str) -> Option<u64> {
    let response = read(endpoint, "/models").ok()?;
    if response.status != 200 {
        return None;
    }
    for entry in response.body["data"].as_array()? {
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        if id != model && id.rsplit_once('/').is_none_or(|(_, slug)| slug != model) {
            continue;
        }
        if let Some(n) =
            launch_ctx_from_args(&entry["status"]["args"], entry["context_length"].as_u64())
        {
            return Some(n);
        }
    }
    None
}
pub fn llamacpp_context(endpoint: &LocalEndpoint, model: &str) -> Option<u64> {
    for path in [
        format!("/props?model={}&autoload=false", quote(model)),
        "/props".into(),
    ] {
        let response = read(endpoint, &path).ok()?;
        if response.status != 200 {
            continue;
        }
        if let Some(n) = context(&response.body) {
            return Some(n);
        }
        if let Some(n) = response.body["default_generation_settings"]["n_ctx"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| *n > 0)
        {
            return Some(n);
        }
    }
    router_launch_ctx(endpoint, model)
}
fn properties(endpoint: &LocalEndpoint, model: Option<&str>) -> io::Result<Value> {
    let suffix = model
        .map(|m| format!("?model={}&autoload=false", quote(m)))
        .unwrap_or_default();
    for path in ["/v1/props", "/props"] {
        let r = read(endpoint, &format!("{path}{suffix}"))?;
        if r.status == 200 && r.body.get("default_generation_settings").is_some() {
            return Ok(r.body);
        }
    }
    Ok(Value::Null)
}
pub fn apply_llamacpp_props(cache: &mut Value, endpoint: &LocalEndpoint) -> io::Result<()> {
    let props = properties(endpoint, None)?;
    if let Some(n) = context(&props) {
        if let Some(alias) = props["model_alias"]
            .as_str()
            .filter(|&name| cache[name].is_object())
        {
            cache[alias]["context_length"] = json!(n);
        }
        return Ok(());
    }
    let children = read(endpoint, "/models")?.body;
    let mut probes = 0;
    for child in children["data"].as_array().into_iter().flatten() {
        let Some(id) = child["id"].as_str().filter(|&id| cache[id].is_object()) else {
            continue;
        };
        let status = &child["status"];
        let live = if probes < 16 && matches!(status["value"].as_str(), Some("loaded" | "ready")) {
            probes += 1;
            properties(endpoint, Some(id))
                .ok()
                .as_ref()
                .and_then(context)
        } else {
            None
        };
        if let Some(n) = live
            .or_else(|| launch_ctx_from_args(&status["args"], cache[id]["context_length"].as_u64()))
        {
            cache[id]["context_length"] = json!(n);
        }
    }
    Ok(())
}

crate::hermes_cli::config::readers! {
    Settings {
        n_ctx,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        context_length,
        id => "",
        status,
    }
    Status {
        args,
        value,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Props {
        default_generation_settings,
        model_alias,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Child {
        id,
        status,
    }
    Settings {
        n_ctx,
    }
}
