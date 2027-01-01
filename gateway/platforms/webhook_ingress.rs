//! Durable webhooks: compare committed input before returning an existing receipt.
use crate::gateway::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_ingress_media::ingress_fingerprint,
};
use serde_json::{json, Value};
fn conflict() -> AuthorityRefusal {
    AuthorityRefusal::new("admission_conflict")
}
fn received_forms(input: Value) -> SessionResult<[Value; 2]> {
    let mut earlier = input.clone();
    let event = earlier["native_text_v1"]["event"]
        .as_object_mut()
        .ok_or_else(conflict)?;
    event.insert("allow_gateway_control".into(), json!(true));
    Ok([input, earlier])
}
pub fn same_delivery(row: &Value, payload: &Value, raw: Option<&Value>) -> SessionResult<bool> {
    let retained = &row["payload"]["native_text_v1"];
    if !retained.is_object() || !payload["native_text_v1"].is_object() {
        return Err(conflict());
    }
    let mut current = payload.clone();
    let native = current["native_text_v1"]
        .as_object_mut()
        .ok_or_else(conflict)?;
    if retained.get("webhook_identity").is_none() {
        native.remove("webhook_identity");
    }
    if let Some(hash) = retained.get("ingress_sha256") {
        let expected = hash.as_str().ok_or_else(conflict)?;
        for form in received_forms(current)? {
            if ingress_fingerprint(&form, raw)? == expected {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    if retained.get("webhook_delivery").is_none() && retained.get("webhook_route").is_none() {
        native.remove("webhook_delivery");
        native.remove("webhook_route");
        if retained.get("provenance").is_none() {
            native.remove("provenance");
        }
    }
    Ok(received_forms(current)?.contains(&row["payload"]))
}
/// Rows must be fetched by the current authority for this principal and request ID.
pub fn webhook_retry<'a>(
    rows: &'a [Value],
    payload: &Value,
    raw: Option<&Value>,
) -> SessionResult<Option<&'a Value>> {
    match rows {
        [] => Ok(None),
        [row] if same_delivery(row, payload, raw)? => Ok(Some(row)),
        _ => Err(conflict()),
    }
}
pub struct Settlement<'a> {
    pub session: &'a str,
    pub admission: &'a str,
    pub generation: u64,
    pub admission_epoch: &'a Value,
    pub reason: &'static str,
}
pub fn finalize_webhook(
    receipt: &Value,
    end: impl FnOnce(Settlement<'_>) -> SessionResult<bool>,
) -> SessionResult<bool> {
    if receipt["status"] != "terminal" || receipt["execution_generation"].is_null() {
        return Ok(false);
    }
    if receipt["authority_epoch"].is_null() {
        return Err(conflict());
    }
    end(Settlement {
        session: receipt["ref"]["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(conflict)?,
        admission: receipt["admission_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(conflict)?,
        generation: receipt["execution_generation"]
            .as_u64()
            .ok_or_else(conflict)?,
        admission_epoch: &receipt["authority_epoch"],
        reason: "webhook_complete",
    })
}

crate::hermes_cli::config::readers! {
    RouteConfig {
        coalesce,
    }
}

crate::native::inputs::required! {
    Earlier {
        native_text_v1,
    }
    Envelope {
        event,
        route,
        source,
    }
    Keyed {
        native_text_v1,
    }
    Payload {
        native_text_v1,
    }
    Retained {
        event,
        ingress_sha256,
        source,
    }
    Row {
        payload,
        target_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Hooks {
        pre_gateway_dispatch ["pre_gateway_dispatch"],
    }
    Retained {
        ingress_sha256 ["ingress_sha256"],
        provenance ["provenance"],
        webhook_delivery ["webhook_delivery"],
        webhook_route ["webhook_route"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    RouteConfig {
        coalesce,
    }
}

crate::native::inputs::assign! {
    Envelope {
        set_route ["route"],
    }
}
