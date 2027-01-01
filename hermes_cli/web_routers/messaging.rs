use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new(
        "POST",
        "/api/messaging/whatsapp/onboarding/start",
        "start_whatsapp_onboarding",
    )
    .router("messaging")
    .body("WhatsAppOnboardingStart", true)
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/messaging/whatsapp/onboarding/{pairing_id}",
        "get_whatsapp_onboarding_status",
    )
    .router("messaging")
    .params(&[Param::new("pairing_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/messaging/whatsapp/onboarding/{pairing_id}/apply",
        "apply_whatsapp_onboarding",
    )
    .router("messaging")
    .body("WhatsAppOnboardingApply", true)
    .params(&[
        Param::new("pairing_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/messaging/whatsapp/onboarding/{pairing_id}",
        "cancel_whatsapp_onboarding",
    )
    .router("messaging")
    .params(&[Param::new("pairing_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/messaging/telegram/onboarding/start",
        "start_telegram_onboarding",
    )
    .router("messaging")
    .body("TelegramOnboardingStart", true),
    Route::new(
        "GET",
        "/api/messaging/telegram/onboarding/{pairing_id}",
        "get_telegram_onboarding_status",
    )
    .router("messaging")
    .params(&[Param::new("pairing_id", Kind::Str, true)]),
    Route::new(
        "POST",
        "/api/messaging/telegram/onboarding/{pairing_id}/apply",
        "apply_telegram_onboarding",
    )
    .router("messaging")
    .body("TelegramOnboardingApply", true)
    .params(&[
        Param::new("pairing_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "DELETE",
        "/api/messaging/telegram/onboarding/{pairing_id}",
        "cancel_telegram_onboarding",
    )
    .router("messaging")
    .params(&[Param::new("pairing_id", Kind::Str, true)]),
    Route::new("GET", "/api/messaging/platforms", "get_messaging_platforms")
        .router("messaging")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "GET",
        "/api/messaging/platforms/signature",
        "get_messaging_platforms_signature",
    )
    .router("messaging")
    .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/messaging/catalog/{name}/install",
        "install_messaging_catalog_platform",
    )
    .router("messaging")
    .body("MessagingCatalogInstall", true)
    .params(&[
        Param::new("name", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "PUT",
        "/api/messaging/platforms/{platform_id}",
        "update_messaging_platform",
    )
    .router("messaging")
    .body("MessagingPlatformUpdate", true)
    .params(&[
        Param::new("platform_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
    Route::new(
        "POST",
        "/api/messaging/platforms/{platform_id}/test",
        "test_messaging_platform",
    )
    .router("messaging")
    .params(&[
        Param::new("platform_id", Kind::Str, true),
        Param::new("profile", Kind::Str, false),
    ]),
];

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "WHATSAPP_NPM_INSTALL_TIMEOUT",
        InputType::Integer,
        Some("300"),
    )]
};

crate::hermes_cli::config::readers! {
    Config {
        platforms,
    }
    PlatCfg {
        home_channel,
        enabled,
        extra_dm_policy ["extra", "dm_policy"],
    }
}

pub fn matches_whatsapp_onboarding_terminal_statuses(value: &str) -> bool {
    matches!(value, "connected" | "error" | "expired" | "cancelled")
}

crate::native::patterns::compiled!(TELEGRAM_USER_ID_PATTERN, r#"\A(?:\d+)\z"#);

crate::native::inputs::fields! {
    Payload {
        account,
        bot_username || "",
        error || "WhatsApp pairing failed.",
        error_message,
        event || "",
        me,
        owner_user_id,
        qr || "",
        qr_payload,
        status || "",
        user,
    }
}

pub const WHATSAPP_ONBOARDING_TTL_SECONDS: usize = 600;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        applied,
        error,
        pending,
        platforms || {},
        reasons || {},
    }
    Config {
        platforms || {},
    }
    RuntimePlatform {
        error_code,
        error_message,
        ingress_url,
        mirrored_from,
        state,
        updated_at,
    }
}

crate::native::inputs::required! {
    Answer {
        error,
    }
    Entry {
        env_vars,
        id,
        name,
        required_env,
    }
    Field {
        is_set,
        key,
        required,
    }
    Live {
        applied,
    }
    Payload {
        configured,
        enabled,
        env_vars,
        error_message,
        gateway_running,
        state,
    }
    RestartResult {
        restart_started,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Card {
        env_value_rules || {},
    }
    Entry {
        env_info => {},
    }
    PlatCfg {
        enabled,
        extra => {},
        home_channel,
    }
    Previous {
        pid,
    }
    Rt {
        exit_reason,
        platforms,
    }
    User {
        id || "",
        name || "",
    }
}

crate::native::inputs::assign! {
    Live {
        set_detail ["detail"],
    }
    Payload {
        set_whatsapp_setup ["whatsapp_setup"],
    }
}

crate::native::inputs::checks! {
    Answer {
        has_error ["error"] truthy,
        has_pending ["pending"] truthy,
    }
    Payload {
        has_error_message ["error_message"] truthy,
    }
    RuntimePlatform {
        has_mirrored_from ["mirrored_from"] truthy,
    }
}

crate::native::inputs::normalized! {
    Payload {
        bot_username_strip ["bot_username"] trim true true => "",
        event_strip ["event"] trim true true => "",
        qr_strip ["qr"] trim true true => "",
        status_strip ["status"] trim true true => "",
    }
    User {
        id_strip ["id"] trim true true => "",
        name_strip ["name"] trim true true => "",
    }
}
