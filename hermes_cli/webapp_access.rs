use super::dashboard_auth::{prefix::normalise_prefix, request_utils::Origin};
use std::net::IpAddr;
pub fn public_url(raw: &str) -> Option<String> {
    let raw = raw.trim().strip_prefix("https://")?;
    let (host, path) = raw.split_once('/').unwrap_or((raw, ""));
    let root = format!("https://{host}");
    let origin = Origin::parse(&root)?;
    if origin.host == "localhost"
        || origin.host.ends_with(".localhost")
        || origin
            .host
            .parse::<IpAddr>()
            .is_ok_and(|v| !crate::gateway::webapp_listener::specific_address(v))
    {
        return None;
    }
    Some(format!("{root}{}", normalise_prefix(path).ok()?))
}

crate::hermes_cli::config::readers! {
    Cfg {
        webapp,
    }
}

crate::native::failure::named! {
    WebappAccessError: ["RuntimeError", "Exception"],
}

pub fn matches_loopback_hosts(value: &str) -> bool {
    matches!(value, "127.0.0.1" | "::1" | "localhost")
}

crate::native::inputs::fields! {
    Response {
        error || "",
        ok,
        result,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Block {
        port,
    }
    Record {
        callback,
        client_id,
        own_client,
        portal,
    }
    Result {
        name,
        pid,
        start_time,
    }
    Status {
        free_tier,
        logged_in,
    }
}

pub const PORT_CLAIM_TIMEOUT_SECONDS: f64 = 10.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        webapp,
    }
}

crate::native::inputs::required! {
    Gateway {
        url,
    }
    Record {
        callback,
    }
    Registration {
        callback,
        client_id,
        name,
        path,
        portal,
    }
    Response {
        result,
    }
    Result {
        client_id,
    }
    Status {
        enabled,
        gateway,
        port,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        webapp,
    }
    Document {
        webapp,
    }
    Gateway {
        state,
        url,
    }
    Registration {
        name,
        updated,
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_webapp ["webapp"],
    }
    Document {
        set_webapp ["webapp"],
    }
}

crate::native::inputs::checks! {
    Gateway {
        state_is_not_serving ["state"] ne => "serving",
    }
    Record {
        own_client_is_not_true ["own_client"] ne => true,
    }
    Response {
        has_ok ["ok"] truthy,
    }
}
