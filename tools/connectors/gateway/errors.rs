use serde_json::{json, Value};
pub const REPLAY_STOPPED_CODE: &str = "OUTCOME_UNKNOWN";
pub const REPLAY_STOPPED_MESSAGE:&str="STOPPED: the account this call acts as changed after it was approved, so Amateras did not send its automatic retry. An earlier attempt was already sent and its outcome is unknown: the action may have completed. Do NOT retry or resubmit it.";
pub const REPLAY_STOPPED_HINT:&str="Check whether the original action took effect (with a read-only call, or by asking the user) and tell the user before sending it again; a new call is a new request and could repeat it.";
pub const FALLBACK_WITHHELD_MESSAGE:&str="STOPPED: Amateras did not send its automatic fallback request, because an earlier attempt was already sent and its outcome is unknown: the action may have completed. Do NOT retry or resubmit it.";
pub const EARLIER_SEND_UNCERTAIN_MESSAGE:&str="STOPPED: an earlier attempt of this call was already sent and its outcome is unknown: the action may have completed. Amateras's automatic retry of it then failed{failed}, which does not show whether the earlier attempt ran. Do NOT retry or resubmit it.";
pub const FINAL_SEND_UNCERTAIN_MESSAGE:&str="STOPPED: this call was sent, but no answer showed how it ended{failed}: the reply was lost or unreadable, or carried no result for the call (a timeout, a gateway failure or a redirect). Its outcome is unknown: the action may have completed. Do NOT retry or resubmit it.";
pub const SIDE_AGENT_HINT:&str="This app is not connected. Only the main agent can connect it, so report that back instead of trying to connect it here.";
pub const CARD_HINT:&str="This app is not connected. Call manage_connections to open a connection card for it; there is no link to show the user.";
pub const EXPIRED_SIDE_AGENT_HINT:&str="This app's connection expired. Only the main agent can reconnect it, so report that back instead of trying to reconnect it here.";
pub const EXPIRED_CARD_HINT:&str="This app's connection expired. Call manage_connections with action 'reconnect' to open a connection card for it; there is no link to show the user.";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    Auth,
    Unavailable,
    Conflict,
    RateLimited,
    NoResponse,
    Refused,
    Gateway,
}
#[derive(Clone, Debug)]
pub struct ToolGatewayError {
    pub code: String,
    pub message: String,
    pub status: Option<u16>,
    pub request_id: Option<String>,
    pub kind: FailureKind,
    pub retryable: bool,
    pub retry_after: Option<f64>,
    pub after_answer: bool,
}
pub type GatewayResult<T> = Result<T, ToolGatewayError>;
impl ToolGatewayError {
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            status: None,
            request_id: None,
            kind: FailureKind::Gateway,
            retryable: false,
            retry_after: None,
            after_answer: false,
        }
    }
    pub fn refuse(code: &str, message: &str) -> Self {
        Self {
            kind: FailureKind::Refused,
            ..Self::new(code, message)
        }
    }
    pub fn no_response() -> Self {
        Self {
            kind: FailureKind::NoResponse,
            retryable: true,
            ..Self::new("TRANSPORT_ERROR", "No connection established.")
        }
    }
    pub fn mark_after_gateway_answer(mut self) -> Self {
        self.after_answer = true;
        self
    }
    pub fn proven_unanswered(&self) -> bool {
        self.kind == FailureKind::NoResponse && self.status.is_none() && !self.after_answer
    }
    pub fn carries_gateway_answer(&self) -> bool {
        self.after_answer
            || (!self.proven_unanswered()
                && (self.status.is_some()
                    || (self.kind != FailureKind::Refused
                        && !matches!(
                            self.code.as_str(),
                            "NO_ORIGIN"
                                | "not_set_up"
                                | "FILE_NOT_ALLOWED"
                                | "FILE_TOO_LARGE"
                                | "TREE_TOO_LARGE"
                                | "FILE_TYPE_NOT_ALLOWED"
                                | "PULL_TARGET_NOT_ALLOWED"
                                | "PULL_TARGET_NOT_EMPTY"
                        ))))
    }
}
pub fn opt_str(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
pub fn parse_gateway_error(
    status: u16,
    body: &Value,
    retry_after_seconds: Option<f64>,
) -> ToolGatewayError {
    let env = &body["error"];
    let nested = if env.is_object() { env } else { body };
    let code = opt_str(env)
        .or_else(|| opt_str(&nested["code"]))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("HTTP_{status}"));
    let message = if let Some(s) = opt_str(body) {
        s.chars().take(500).collect()
    } else {
        opt_str(&nested["message"])
            .map(str::to_owned)
            .unwrap_or_else(|| format!("tool gateway request failed with status {status}"))
    };
    let kind = match status {
        401 | 403 => FailureKind::Auth,
        404 => FailureKind::Unavailable,
        409 => FailureKind::Conflict,
        429 => FailureKind::RateLimited,
        _ => FailureKind::Gateway,
    };
    let retry_after = (status == 429).then(|| {
        retry_after_seconds
            .filter(|f| f.is_finite() && *f >= 0.)
            .or_else(|| {
                body["retryAfterMs"]
                    .as_f64()
                    .filter(|f| f.is_finite() && *f > 0.)
                    .map(|n| n / 1000.)
            })
            .unwrap_or(1.)
    });
    ToolGatewayError {
        code,
        message,
        status: Some(status),
        request_id: body.get("requestId").filter(|v| !v.is_null()).map(|v| {
            v.as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string())
        }),
        kind,
        retryable: status >= 500 || status == 429,
        retry_after,
        after_answer: true,
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Side,
    Card,
    Local,
}
pub fn render_connection_required(
    code: &str,
    connector: &str,
    message: &str,
    surface: Surface,
) -> Value {
    let expired = code == "CONNECTION_EXPIRED";
    let app = if connector.is_empty() {
        "This connector".to_owned()
    } else {
        format!("The {connector} connector")
    };
    let msg = if !message.is_empty() {
        message.into()
    } else if expired {
        format!("{app} connection for this account has expired and must be reconnected.")
    } else {
        format!("{app} is not connected for this account.")
    };
    let mut out = json!({"code":code,"message":msg});
    if !connector.is_empty() {
        out["connector"] = json!(connector);
    }
    out["hint"] = json!(match surface {
        Surface::Side =>
            if expired {
                EXPIRED_SIDE_AGENT_HINT
            } else {
                SIDE_AGENT_HINT
            },
        Surface::Card =>
            if expired {
                EXPIRED_CARD_HINT
            } else {
                CARD_HINT
            },
        Surface::Local => "Check the local connector account settings.",
    });
    if surface == Surface::Card {
        out["connect_card_available"] = json!(true);
    }
    out
}
pub fn uncertain_outcome(error: &Value, surface: Surface, final_send: bool) -> Value {
    let code = opt_str(&error["code"]).unwrap_or_default();
    let tag = if code.len() <= 64
        && code.starts_with(|c: char| c.is_ascii_uppercase())
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        format!(" ({code})")
    } else {
        String::new()
    };
    let message = (if final_send {
        FINAL_SEND_UNCERTAIN_MESSAGE
    } else {
        EARLIER_SEND_UNCERTAIN_MESSAGE
    })
    .replace("{failed}", &tag);
    let connector = opt_str(&error["connector"]).unwrap_or_default();
    let mut out = if matches!(code, "CONNECTION_REQUIRED" | "CONNECTION_EXPIRED") {
        let mut p = render_connection_required(code, connector, &message, surface);
        if let Some(id) = opt_str(&error["connection_id"]) {
            p["connection_id"] = json!(id);
        }
        p
    } else {
        json!({"message":message})
    };
    if !connector.is_empty() {
        out["connector"] = json!(connector);
    }
    out["code"] = json!(REPLAY_STOPPED_CODE);
    let hint=opt_str(&out["hint"]).map(|s|format!("{s} Reconnecting does not show whether the earlier attempt ran. {REPLAY_STOPPED_HINT}")).unwrap_or_else(||REPLAY_STOPPED_HINT.into());
    out["hint"] = json!(hint);
    out
}
crate::native::failure::named! {
    GatewayAuthError: ["ToolGatewayError", "RuntimeError", "Exception"],
    GatewayUnavailable: ["ToolGatewayError", "RuntimeError", "Exception"],
    IdempotencyConflict: ["ToolGatewayError", "RuntimeError", "Exception"],
}

pub fn lookup_uncertain_link_hints(key: &str) -> Option<&'static str> {
    match key {
        "CONNECTION_REQUIRED" => {
            Some("This app is not connected. Show the user the connect_url to connect it.")
        }
        "CONNECTION_EXPIRED" => {
            Some("The connection expired. Show the user the connect_url to reconnect.")
        }
        _ => None,
    }
}

crate::native::patterns::compiled!(QUOTABLE_CODE_PATTERN, r#"\A(?:[A-Z][A-Z0-9_]{0,63})\z"#);

crate::native::inputs::fields! {
    Body {
        code,
        error,
        message || "",
        request_id ["requestId"],
        retry_after_ms ["retryAfterMs"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Error {
        code || "",
        connect_url,
        connection_id,
        connector,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        code,
        message || "",
    }
}

crate::native::inputs::required! {
    Body {
        code,
    }
}

crate::native::inputs::edits! {
    Payload {
        pop_hint remove ["hint"] => null,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_code ["code"],
        set_connect_card_available ["connect_card_available"] => true,
        set_connect_url ["connect_url"],
        set_connection_id ["connection_id"],
        set_connector ["connector"],
        set_hint ["hint"],
    }
}

crate::native::inputs::checks! {
    Body {
        has_code ["code"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answered_transport_code_is_not_proof() {
        let e = parse_gateway_error(
            429,
            &json!({"error":"TRANSPORT_ERROR","retryAfterMs":125}),
            None,
        );
        assert_eq!(e.retry_after, Some(0.125));
        assert!(!e.proven_unanswered());
        assert!(ToolGatewayError::no_response()
            .mark_after_gateway_answer()
            .carries_gateway_answer());
    }
}
