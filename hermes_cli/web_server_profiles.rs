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

crate::native::inputs::fields! {
    @module option_inputs;
    Aux {
        model || "unknown",
        task || "",
    }
    Config {
        approvals,
    }
    Item {
        id,
    }
    Row {
        input_tokens || 0,
        model || "unknown",
        output_tokens || 0,
    }
}

crate::native::inputs::edits! {
    Target {
        setdefault_aux_tasks insert ["aux_tasks"] => [],
    }
}
