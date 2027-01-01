//! Machine-readable Gateway receipts. A local ticket stays in its opaque
//! handle, separate from status JSON, logs and diagnostics.
use super::{
    gateway_runtime::{
        ensure_gateway_runtime, ready_owner, verdict, EnsureOptions, GatewayDiscovery, RuntimeHost,
    },
    gateway_runtime_attach::{attach_gateway, failure_message, Host, Ticket},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path};

pub struct Reply {
    pub payload: Value,
    pub code: i32,
    pub ticket: Option<Ticket>,
}

fn invalid() -> Reply {
    Reply {
        payload: json!({"state":"inaccessible","reason_code":"invalid_invocation","endpoint":null}),
        code: 2,
        ticket: None,
    }
}

pub fn ensure_exit_code(result: &GatewayDiscovery) -> i32 {
    match result.reason_code.as_str() {
        "deadline" => 5,
        "authorization" | "profile_mismatch" | "gateway_elevated" | "gateway_other_session" => 4,
        _ => match result.state.as_str() {
            "ready" => 0,
            "incompatible" => 3,
            "draining" => 6,
            "starting" | "absent" => 5,
            _ => 7,
        },
    }
}

pub fn verdict_payload(result: &GatewayDiscovery, code_sha: Option<&str>) -> Value {
    json!({"state":result.state,"reason_code":(!result.reason_code.is_empty()).then_some(&result.reason_code),
        "detail":(!result.detail.is_empty()).then_some(&result.detail),
        "endpoint":result.endpoint.as_ref().map(|ep| ep.payload()),"client_code_sha":code_sha})
}

pub fn cmd_gateway_ensure(
    host: &impl RuntimeHost,
    home: &Path,
    timeout: f64,
    no_replace: bool,
    sha: Option<&str>,
) -> Reply {
    if !timeout.is_finite() || timeout <= 0.0 {
        return invalid();
    }
    let receipt = ensure_gateway_runtime(
        host,
        home,
        EnsureOptions {
            timeout: Some(timeout),
            replace_existing: !no_replace,
            ..Default::default()
        },
    );
    Reply {
        payload: verdict_payload(&receipt, sha),
        code: ensure_exit_code(&receipt),
        ticket: None,
    }
}

pub fn cmd_gateway_attach(
    host: &dyn Host,
    home: &Path,
    start: bool,
    recover: bool,
    timeout: f64,
    service_session: bool,
    sha: Option<&str>,
) -> Reply {
    let context = json!({"windows_service_session":service_session});
    if !timeout.is_finite() || timeout <= 0.0 || (start && recover) {
        let mut reply = invalid();
        reply.payload["start_context"] = context;
        return reply;
    }
    let (receipt, ticket) = if service_session && (start || recover) {
        (verdict("inaccessible", "gateway_elevated"), None)
    } else {
        match attach_gateway(host, home, start, recover, timeout) {
            Ok(attached) => (attached.receipt, attached.ticket),
            Err(_) => (verdict("inaccessible", "ticket_unavailable"), None),
        }
    };
    let mut payload = verdict_payload(&receipt, sha);
    payload["start_context"] = context;
    let code = if ticket.is_some() {
        0
    } else {
        payload["message"] = failure_message(&receipt).into();
        ensure_exit_code(&receipt)
    };
    Reply {
        payload,
        code,
        ticket,
    }
}

pub fn cmd_gateway_service_status(status: Option<&Value>) -> Reply {
    let mut payload = json!({"available":false,"backend":null,"installed":false,
        "enabled":false,"choice":null,"managed":false,"reason":"error"});
    let mut code = 1;
    if let Some(status) = status.filter(|s| s.is_object()) {
        for key in ["available", "installed", "enabled", "managed"] {
            payload[key] = status[key].as_bool().unwrap_or(false).into();
        }
        for key in ["backend", "choice", "reason"] {
            payload[key] = status[key]
                .as_str()
                .filter(|s| {
                    s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                })
                .map(Value::from)
                .unwrap_or_default();
        }
        code = 0;
    }
    Reply {
        payload,
        code,
        ticket: None,
    }
}

pub fn answer_service_status_early(argv: &[&str]) -> bool {
    argv.starts_with(&["gateway", "service-status"]) && argv[2..].iter().all(|s| *s == "--json")
}

pub fn early_timeout(argv: &[&str]) -> Option<f64> {
    let ["gateway", verb, rest @ ..] = argv else {
        return None;
    };
    let allowed: &[&str] = match *verb {
        "ensure" => &["--json", "--no-replace"],
        "attach" => &["--json", "--start", "--recover"],
        _ => return None,
    };
    let mut seen = BTreeSet::new();
    let mut budget = 60.0_f64;
    let mut args = rest.iter().copied();
    while let Some(flag) = args.next() {
        if !seen.insert(flag) {
            return None;
        }
        if flag == "--timeout" {
            budget = args.next()?.parse().ok()?;
        } else if !allowed.contains(&flag) {
            return None;
        }
    }
    if seen.contains("--start") && seen.contains("--recover") {
        return None;
    }
    (budget.is_finite() && budget > 0.0).then(|| (budget / 4.0).min(1.0))
}

pub fn answer_ready_owner_early(
    host: &(impl RuntimeHost + Host),
    home: &Path,
    argv: &[&str],
    sha: &str,
    startup_may_decide: bool,
    maintenance_settled: bool,
) -> Option<Reply> {
    let timeout = early_timeout(argv)?;
    if sha.is_empty() || startup_may_decide || !maintenance_settled || cfg!(windows) {
        return None;
    }
    let receipt = ready_owner(host, home, timeout)?;
    if receipt.endpoint.as_ref()?.code_sha.as_deref() != Some(sha) {
        return None;
    }
    let payload = verdict_payload(&receipt, Some(sha));
    if argv[1] == "ensure" {
        return Some(Reply {
            payload,
            code: 0,
            ticket: None,
        });
    }
    let reply = cmd_gateway_attach(host, home, false, false, timeout, false, Some(sha));
    (reply.ticket.is_some()
        && reply.payload["endpoint"] == payload["endpoint"]
        && reply.payload["state"] == "ready")
        .then_some(reply)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_MANAGED_DIR", InputType::Text, None)]
};

pub const EARLY_TIMEOUT: f64 = 1.0;

crate::native::inputs::required! {
    Payload {
        client_code_sha,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_client_code_sha ["client_code_sha"],
        set_endpoint ["endpoint"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_path_rejects_ambiguous_flags_and_invalid_timeouts() {
        assert_eq!(
            early_timeout(&["gateway", "ensure", "--timeout", "2"]),
            Some(0.5)
        );
        assert!(early_timeout(&["gateway", "attach", "--start", "--recover"]).is_none());
        assert!(early_timeout(&["gateway", "ensure", "--timeout", "NaN"]).is_none());
        assert!(early_timeout(&["gateway", "attach", "--json", "--json"]).is_none());
    }

    #[test]
    fn diagnostic_status_does_not_echo_credentials() {
        let result =
            cmd_gateway_service_status(Some(&json!({"available":true,"secret":"private"})));
        assert!(result.payload.get("secret").is_none());
        assert_eq!(
            ensure_exit_code(&verdict("inaccessible", "authorization")),
            4
        );
        assert_eq!(ensure_exit_code(&verdict("draining", "restart_wait")), 6);
    }
}
