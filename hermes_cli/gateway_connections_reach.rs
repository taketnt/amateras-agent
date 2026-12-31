//! Resolve an explicitly approved target for the local host. No network or ticket exchange.
use super::{
    gateway_connections::find_connection, gateway_connections_normalize::normalize_remote_base_url,
};
use serde_json::Value;

pub const TICKET_TIMEOUT_S: u64 = 8;

#[derive(PartialEq, Eq, Debug)]
pub enum Target {
    Remote {
        id: String,
        base_url: String,
        oauth: bool,
    },
    Ssh {
        id: String,
        address: String,
        profile: String,
    },
}

pub fn resolve_target(
    registry: &Value,
    id: &str,
    expected_revision: u64,
    expected_url: Option<&str>,
    approve: impl FnOnce(&Target) -> bool,
) -> Result<Target, &'static str> {
    if registry["revision"].as_u64() != Some(expected_revision) {
        return Err("connection changed");
    }
    let row = find_connection(registry, id).ok_or("no such connection")?;
    let target = match row["kind"].as_str() {
        Some("remote") => {
            let url = normalize_remote_base_url(row["url"].as_str().ok_or("missing URL")?)?;
            if expected_url.is_some_and(|expected| expected.trim_end_matches('/') != url) {
                return Err("connection changed address");
            }
            Target::Remote {
                id: id.into(),
                base_url: url,
                oauth: row["authMode"] == "oauth",
            }
        }
        Some("ssh") if expected_url.is_none() => {
            let clean = super::gateway_connections_normalize::normalize_ssh_config(row)?;
            Target::Ssh {
                id: id.into(),
                address: super::machine_notes::ssh_target(&clean),
                profile: clean["remoteProfile"].as_str().unwrap_or_default().into(),
            }
        }
        _ => return Err("local or unsupported target"),
    };
    if !approve(&target) {
        return Err("connection not authorized");
    }
    Ok(target)
}

pub fn plugin_ticket_unsupported(status: u16, body: &Value) -> bool {
    let detail = body["detail"].as_str().unwrap_or_default().to_lowercase();
    match status {
        405 => true,
        400 => detail == "unknown socket",
        404 => !detail.contains("profile"),
        _ => false,
    }
}

crate::native::inputs::fields! {
    Body {
        detail || "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pin_destination_before_approval() {
        let r = json!({"revision":1,"connections":[{"kind":"remote","id":"a","url":"https://example.org"}]});
        assert!(resolve_target(&r, "a", 1, Some("https://other.example"), |_| panic!()).is_err());
        assert!(resolve_target(&r, "a", 1, None, |_| false).is_err());
        assert!(plugin_ticket_unsupported(
            400,
            &json!({"detail":"unknown socket"})
        ));
        assert!(!plugin_ticket_unsupported(
            404,
            &json!({"detail":"PROFILE missing"})
        ));
    }
}
