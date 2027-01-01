//! Freeze an authorized destination before enqueueing. No transport is invoked.
use crate::gateway::{
    session_contract::{AuthorityRefusal, SessionResult},
    webhook_targets::is_dispatchable_target,
};
use crate::persistence::core::canonical::canonical_dumps;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write;
fn invalid() -> AuthorityRefusal {
    AuthorityRefusal::new("invalid_params")
}
fn missing() -> AuthorityRefusal {
    AuthorityRefusal::new("not_found")
}
fn decode_v2(token: &str) -> Option<Value> {
    if token.len() > 16384 {
        return None;
    }
    let mut bytes = Vec::new();
    let (mut acc, mut bits) = (0u16, 0);
    for b in token.trim_end_matches('=').bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u16::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bits >= 6 || acc != 0 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}
pub fn route_from_chat_id(id: &str) -> Option<String> {
    let suffix = id.strip_prefix("webhook:")?;
    let route = if let Some(token) = suffix.strip_prefix("v2:") {
        let value = decode_v2(token)?;
        if value.as_array()?.len() != 3 {
            return None;
        }
        value[1].as_str()?.to_owned()
    } else {
        suffix.split_once(':')?.0.to_owned()
    };
    (!route.is_empty()).then_some(route)
}
pub fn route_digest(routes: &Value, chat_id: &str) -> SessionResult<String> {
    let name = route_from_chat_id(chat_id).ok_or_else(missing)?;
    let route = routes
        .get(name.as_str())
        .filter(|v| v.is_object())
        .ok_or_else(missing)?;
    let mut ascii = String::new();
    for c in canonical_dumps(route).encode_utf16() {
        if c < 127 {
            ascii.push(c as u8 as char);
        } else {
            let _ = write!(ascii, "\\u{c:04x}");
        }
    }
    Ok(format!("{:x}", Sha256::digest(ascii.as_bytes())))
}
pub fn validate_destination(delivery: &Value) -> SessionResult<Value> {
    let map = delivery.as_object().ok_or_else(invalid)?;
    let name = delivery["deliver"].as_str().ok_or_else(invalid)?;
    let extra = delivery["deliver_extra"].as_object().ok_or_else(invalid)?;
    if !is_dispatchable_target(&delivery["deliver"])
        || map.keys().any(|k| {
            !matches!(
                k.as_str(),
                "deliver" | "deliver_extra" | "profile" | "route" | "mirror"
            )
        })
        || map.get("mirror").is_some_and(|v| !v.is_boolean())
        || ["profile", "route"]
            .iter()
            .any(|k| !delivery[*k].is_null() && !delivery[*k].is_string())
    {
        return Err(invalid());
    }
    let mut out = json!({"deliver":name,"deliver_extra":{}});
    if name == "github_comment" {
        let repo = extra
            .get("repo")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let (owner, project) = repo.split_once('/').ok_or_else(invalid)?;
        if [owner, project].iter().any(|s| {
            matches!(*s, "" | "." | "..")
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        }) {
            return Err(invalid());
        }
        let number = extra.get("pr_number").ok_or_else(invalid)?;
        let valid_number = number.as_u64().is_some_and(|n| n > 0)
            || number.as_str().is_some_and(|s| {
                s.bytes().all(|b| b.is_ascii_digit()) && s.bytes().any(|b| b != b'0')
            });
        if !valid_number {
            return Err(invalid());
        }
        out["deliver_extra"] = json!({"repo":repo,"pr_number":number});
    } else if name != "log" {
        for key in ["chat_id", "message_thread_id", "thread_id"] {
            if let Some(v) = extra.get(key) {
                if !(v.is_null() || v.is_string() || v.is_i64() || v.is_u64()) {
                    return Err(invalid());
                }
                out["deliver_extra"][key] = v.clone();
            }
        }
    }
    if delivery["profile"].as_str().is_some_and(|s| !s.is_empty()) {
        out["profile"] = delivery["profile"].clone();
    }
    if delivery["mirror"] == true {
        out["mirror"] = true.into();
        if delivery["route"].as_str().is_some_and(|s| !s.is_empty()) {
            out["route"] = delivery["route"].clone();
        }
    }
    Ok(out)
}
pub fn snapshot_destination(
    delivery: &Value,
    home: impl FnOnce(Option<&str>, &str) -> Option<String>,
) -> SessionResult<Value> {
    let mut out = validate_destination(delivery)?;
    let target = out["deliver"].as_str().ok_or_else(invalid)?;
    let id = &out["deliver_extra"]["chat_id"];
    if !matches!(target, "log" | "github_comment")
        && (!crate::native::json_truthy(id) || id.as_str().is_some_and(|s| s.trim().is_empty()))
    {
        let resolved = home(out["profile"].as_str(), target)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(missing)?;
        out["deliver_extra"]["chat_id"] = resolved.into();
    }
    Ok(out)
}
/// Supply only scoped authority records. The verifier must authenticate provenance and adapter binding.
pub fn retained_destination(
    routes: &Value,
    chat_id: &str,
    records: Option<&[Value]>,
    local: &Value,
    verify: impl FnOnce(&Value, &str) -> SessionResult<()>,
) -> SessionResult<Value> {
    let Some(records) = records else {
        return validate_destination(local);
    };
    let [payload] = records else {
        return Err(missing());
    };
    verify(payload, chat_id)?;
    let env = &payload["native_text_v1"];
    if env["webhook_route"] != route_digest(routes, chat_id)? {
        return Err(AuthorityRefusal::new("admission_conflict"));
    }
    validate_destination(&env["webhook_delivery"])
}

#[test]
fn comment_snapshot_keeps_only_repository_and_number() {
    let mut input = json!({"deliver":"github_comment","deliver_extra":{"repo":"org/project-1","pr_number":"42","chat_id":"discard"},"mirror":true,"route":"review"});
    assert_eq!(
        snapshot_destination(&input, |_, _| panic!()).unwrap(),
        json!({"deliver":"github_comment","deliver_extra":{"repo":"org/project-1","pr_number":"42"},"mirror":true,"route":"review"})
    );
    for n in [json!(0), json!(""), json!("-1"), json!(true), json!(1.2)] {
        input["deliver_extra"]["pr_number"] = n;
        assert!(validate_destination(&input).is_err());
    }
    input["deliver_extra"]["pr_number"] = json!(2);
    for name in ["abc", "x/y/z", "x/", "a/b c", "a/.."] {
        input["deliver_extra"]["repo"] = json!(name);
        assert!(validate_destination(&input).is_err());
    }
}

crate::native::inputs::fields! {
    Extra {
        pr_number,
        repo,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        profile,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Envelope {
        provenance,
    }
}

crate::native::inputs::required! {
    Delivery {
        deliver,
        deliver_extra,
        profile,
        route,
    }
    Payload {
        native_text_v1,
    }
    Result {
        deliver,
        deliver_extra,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Delivery {
        profile,
        route,
    }
    Envelope {
        webhook_delivery,
        webhook_route,
    }
}

crate::native::inputs::assign! {
    Result {
        set_mirror ["mirror"] => true,
        set_profile ["profile"],
        set_route ["route"],
    }
}

crate::native::inputs::checks! {
    Delivery {
        has_profile ["profile"] truthy,
        has_route ["route"] truthy,
        mirror_is_true ["mirror"] eq => true,
        profile_is_not_null ["profile"] ne => null,
        route_is_not_null ["route"] ne => null,
    }
}
