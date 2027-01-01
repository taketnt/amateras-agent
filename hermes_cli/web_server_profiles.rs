pub fn is_current_profile(profile: Option<&str>) -> bool {
    profile.is_none_or(|s| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("current"))
}
pub fn serving_profile_name<'a>(profile: Option<&'a str>, current: &'a str) -> &'a str {
    if is_current_profile(profile) {
        current
    } else {
        profile.unwrap_or(current).trim()
    }
}

crate::hermes_cli::config::readers! {
    Config {
        approvals,
    }
}

crate::native::inputs::fields! {
    Payload {
        data,
    }
}

crate::native::inputs::required! {
    Entry {
        id,
    }
}
