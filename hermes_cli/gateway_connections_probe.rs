//! Status interpretation only. No credential access, tunnelling or HTTP client.
use crate::utils::url_safety::http_url_syntax_error;
use serde_json::{json, Value};

pub const TIMEOUT_S: f64 = 8.0;

pub struct Observation<'a> {
    pub connection_id: &'a str,
    pub base_url: &'a str,
    pub status: u16,
    pub body: &'a [u8],
}

pub fn probe_connection(
    registry: &Value,
    id: &str,
    local_version: &str,
    observed: Option<&Observation<'_>>,
) -> Result<Value, String> {
    let entry = registry["connections"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["id"] == id && !id.is_empty())
        .ok_or("Unknown gateway connection.")?;
    match entry["kind"].as_str() {
        Some("local") => return Ok(json!({"ok":true,"baseUrl":null,"version":local_version})),
        Some("remote") => {}
        _ => return Err("Unsupported gateway transport.".into()),
    }
    let url = entry["url"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches('/');
    if url.is_empty() || url.contains(['@', '?', '#']) || http_url_syntax_error(url).is_some() {
        return Err("This connection has no valid public gateway address.".into());
    }
    let response = observed
        .filter(|v| v.connection_id == id && v.base_url.trim_end_matches('/') == url)
        .ok_or("No matching gateway status observation.")?;
    let code = response.status;
    match code {
        401 | 403 => {
            return Err(format!(
                "The gateway refused the saved credential (HTTP {code})."
            ))
        }
        200..=399 => {}
        _ => return Err(format!("The gateway answered HTTP {code}.")),
    }
    let body = serde_json::from_slice::<Value>(response.body).unwrap_or_default();
    let version = body["version"].as_str().filter(|s| !s.is_empty());
    Ok(json!({"ok":true,"baseUrl":url,"version":version}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observations_are_bound_to_an_entry() {
        let r = json!({"connections":[
            {"id":"l","kind":"local"},
            {"id":"r","kind":"remote","url":"https://example.org"}
        ]});
        assert_eq!(
            probe_connection(&r, "l", "1", None).unwrap()["version"],
            "1"
        );
        let mut obs = Observation {
            connection_id: "r",
            base_url: "https://example.org/",
            status: 403,
            body: b"bad",
        };
        assert!(probe_connection(&r, "r", "", Some(&obs))
            .unwrap_err()
            .contains("403"));
        obs.status = 200;
        assert!(probe_connection(&r, "r", "", Some(&obs)).unwrap()["version"].is_null());
        obs.connection_id = "old";
        assert!(probe_connection(&r, "r", "", Some(&obs)).is_err());
    }
}
