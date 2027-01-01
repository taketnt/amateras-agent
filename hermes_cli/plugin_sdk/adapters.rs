//! Service adapters retain the generation and authorization of their owner.
use super::services::{Service, Services};
use crate::utils::url_safety::http_url_syntax_error;
use serde_json::{json, Value};

pub const DISPOSED_ERROR: &str = "plugin activation has been disposed";
type Result<T> = std::result::Result<T, &'static str>;

pub fn ensure_active(disposed: bool) -> Result<()> {
    if disposed {
        return Err(DISPOSED_ERROR);
    }
    Ok(())
}

pub fn rebuilt(value: Value) -> Result<Value> {
    value
        .is_object()
        .then_some(value)
        .ok_or("expected a mapping")
}

pub fn names(value: &Value) -> Result<Vec<&str>> {
    if let Some(name) = value.as_str() {
        return Ok(vec![name]);
    }
    value
        .as_array()
        .ok_or("expected names")?
        .iter()
        .map(|v| v.as_str().ok_or("invalid name"))
        .collect()
}

/// Remove user information, query strings and fragments before exposing a URL.
pub fn public_url(value: &Value) -> Option<String> {
    let url = value.as_str()?.trim();
    let (scheme, rest) = url.split_once("://")?;
    let boundary = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..boundary].rsplit('@').next()?;
    let tail = &rest[boundary..];
    if tail.contains('@') || tail.to_ascii_lowercase().contains("%40") {
        return None;
    }
    let path = tail.split(['?', '#']).next()?;
    let clean = format!("{scheme}://{host}{path}");
    http_url_syntax_error(&clean).is_none().then_some(clean)
}

fn timeout(seconds: f64) -> Result<f64> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err("invalid timeout");
    }
    Ok(seconds)
}

pub struct Adapters<'a>(pub Services<'a>);

impl Adapters<'_> {
    pub fn call_tool(&self, name: &str, args: &Value) -> Result<Value> {
        if name.is_empty() || !args.is_object() {
            return Err("invalid tool request");
        }
        self.0
            .invoke(Service::Tools, &json!({"name":name,"args":args}))
    }

    pub fn call_mcp(
        &self,
        server: &str,
        tool: &str,
        args: Option<&Value>,
        seconds: f64,
    ) -> Result<Value> {
        if server.is_empty() || tool.is_empty() || args.is_some_and(|v| !v.is_object()) {
            return Err("invalid MCP request");
        }
        let request = json!({
            "server":server, "tool":tool, "args":args.cloned().unwrap_or_else(|| json!({})),
            "timeout":timeout(seconds)?
        });
        let answer = rebuilt(self.0.invoke(Service::Mcp, &request)?)?;
        let error = match &answer["error"] {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            v => Some(v.to_string()),
        };
        Ok(json!({
            "ok":answer["ok"] == true, "result":answer["result"], "error":error,
            "structuredContent":answer["structuredContent"], "truncated":answer["truncated"] == true
        }))
    }

    /// The host owns OAuth state. Only a public status may cross this boundary.
    pub fn oauth_status(&self, client: &str) -> Result<Value> {
        if client.trim().is_empty() {
            return Err("missing client");
        }
        let args = json!({"operation":"oauth_status","client":client});
        let status = rebuilt(self.0.invoke(Service::Http, &args)?)?;
        if !status["scopes"].is_array() {
            return Err("invalid OAuth scopes");
        }
        names(&status["scopes"])?;
        Ok(status)
    }

    pub fn media(&self, operation: &str, args: &Value) -> Result<Value> {
        if !args.is_object() {
            return Err("invalid media arguments");
        }
        match operation {
            "settings" | "max_inbound_bytes" | "accepts_images" => {}
            "transcribe" | "transcribe_local" if args["path"].is_string() => {}
            "synthesize" | "stream_pcm" if args["text"].is_string() => {}
            "native_image" if args["source"].is_string() && args["question"].is_string() => {}
            "cache" if matches!(args["kind"].as_str(), Some("image" | "video")) => {
                let url = args["url"].as_str().ok_or("invalid media URL")?;
                if http_url_syntax_error(url).is_some() {
                    return Err("invalid media URL");
                }
            }
            "save_inbound" => {
                let limit = self
                    .media("max_inbound_bytes", &json!({}))?
                    .as_u64()
                    .ok_or("unknown inbound limit")?;
                let bytes = args["data"].as_array().ok_or("missing inbound data")?;
                if bytes.len() as u64 > limit
                    || !bytes.iter().all(|b| b.as_u64().is_some_and(|n| n < 256))
                    || !matches!(
                        args["kind"].as_str(),
                        Some("image" | "video" | "audio" | "document")
                    ) && !args["kind"].is_null()
                {
                    return Err("invalid inbound media");
                }
            }
            _ => return Err("unsupported media operation"),
        }
        self.0
            .invoke(Service::Media, &json!({"operation":operation,"args":args}))
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        error,
        ok,
        result,
        structured_content ["structuredContent"],
        truncated,
    }
}

crate::native::inputs::checks! {
    Answer {
        ok_is_true ["ok"] eq => true,
        truncated_is_true ["truncated"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_removes_credentials_and_refuses_ambiguous_paths() {
        let url = json!("https://user:pass@example.org/v1?q=private#fragment");
        assert_eq!(public_url(&url).as_deref(), Some("https://example.org/v1"));
        assert!(public_url(&json!("https://example.org/x@y")).is_none());
        assert!(public_url(&json!("https://[")).is_none());
        assert!(timeout(f64::NAN).is_err());
        assert!(ensure_active(true).is_err());
    }
}
