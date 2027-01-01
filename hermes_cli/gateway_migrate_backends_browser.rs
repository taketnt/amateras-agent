//! Sign-in requirements for a separately deployed browser client.
use serde_json::Value;
use std::net::IpAddr;

fn loopback(name: &str) -> bool {
    name.eq_ignore_ascii_case("localhost")
        || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

pub fn launch_link_only(plan: &Value) -> bool {
    plan["new_host"].as_str().is_some_and(loopback)
        && plan["public_url"].as_str().unwrap_or("").is_empty()
}

pub fn plan_sign_in(plan: &Value, host: &Value) -> Result<(), &'static str> {
    if host["registration_required"] == true || host["requires_credential_transfer"] == true {
        return Err("sign-in must be provisioned independently before migration");
    }
    if !launch_link_only(plan) && host["auth_verified"] != true {
        return Err("external listener needs independent authentication verification");
    }
    Ok(())
}

pub fn verify_sign_in(plan: &Value, facts: &Value) -> Result<(), &'static str> {
    if facts["address"] != plan["new_address"] || !facts["address"].is_string() {
        return Err("browser verification is for a different address");
    }
    if launch_link_only(plan) {
        if facts["launch_link_required"] != true {
            return Err("loopback entry gate not verified");
        }
    } else if facts["auth_required"] != true || facts["anonymous_denied"] != true {
        return Err("external access is not confirmed protected");
    }
    Ok(())
}

pub fn after_move_lines(plan: &Value) -> Vec<String> {
    if !plan["new_host"].is_string() {
        return vec![];
    }
    let entry = if launch_link_only(plan) {
        "Use a fresh one-use launch link on this computer."
    } else {
        "Sign in again in each browser. Previous cookies are not transferred."
    };
    vec![
        entry.into(),
        "Legacy page tokens and WebSocket clients will no longer work.".into(),
    ]
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        callback,
        own_client,
    }
    Result {
        callback,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        registration_action,
    }
}

crate::native::inputs::checks! {
    Manifest {
        registration_action_is_not_register ["registration_action"] ne => "register",
    }
    Record {
        own_client_is_not_true ["own_client"] ne => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn wildcard_is_not_local() {
        assert!(!launch_link_only(&json!({"new_host":"0.0.0.0"})));
        assert!(launch_link_only(&json!({"new_host":"::1"})));
        assert!(plan_sign_in(&json!({"new_host":"::"}), &Value::Null).is_err());
    }
}
