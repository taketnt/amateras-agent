use super::profile_channels::platform_for;
use serde_json::Value;
pub fn discover_platform_env_vars<'a>(platform: &str, table: &'a Value) -> Vec<&'a str> {
    let mut vars = table
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, meta)| {
            (meta["category"] == "messaging" && platform_for(key) == Some(platform))
                .then_some(key.as_str())
        })
        .collect::<Vec<_>>();
    vars.sort_unstable();
    vars
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("TELEGRAM_ONBOARDING_URL", InputType::Text, None)]
};

crate::native::records::record! {
    pub struct TelegramOnboardingPairing {
        poll_token: String,
        expires_at: String,
        expires_at_ts: f64,
        bot_token: Option<String> => null,
        bot_username: Option<String> => null,
        owner_user_id: Option<String> => null,
    }
}

pub const ORDERED_WHATSAPP_PAYLOAD_FIELDS: &[&str] = &[
    "status",
    "qr_payload",
    "expires_at",
    "mode",
    "allowed_users",
    "account_id",
    "account_name",
    "account_phone",
    "error",
];

pub fn matches_messaging_keys_page_keys(value: &str) -> bool {
    matches!(
        value,
        "GATEWAY_ALLOW_ALL_USERS" | "GATEWAY_PROXY_KEY" | "GATEWAY_PROXY_URL"
    )
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Override {
        description,
        docs_url => "",
        name,
    }
    Parsed {
        error,
        status || "",
    }
}

crate::native::inputs::required! {
    Override {
        env_vars,
        required_env,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Override {
        env_vars ["env_vars"],
        required_env ["required_env"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Parsed {
        error_or_status ["error", "status"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Info {
        category,
    }
}

crate::native::inputs::assign! {
    Fields {
        set_env_vars ["env_vars"],
        set_required_env ["required_env"],
    }
    RequestKwargs {
        set_json ["json"],
    }
}

crate::native::inputs::checks! {
    Info {
        category_is_messaging ["category"] eq => "messaging",
    }
}
