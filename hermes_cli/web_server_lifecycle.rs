pub fn valid_parent_start_marker(marker: &str) -> bool {
    let Some((platform, value)) = marker.split_once(':') else {
        return false;
    };
    if value.trim() != value || value.is_empty() {
        return false;
    }
    match platform {
        "linux" | "win" | "winms" => value.bytes().all(|c| c.is_ascii_digit()),
        "ps" => {
            value
                .split_whitespace()
                .any(|part| part.len() == 4 && part.bytes().all(|b| b.is_ascii_digit()))
                && value.split_whitespace().any(|part| {
                    part.len() == 8
                        && part.split(':').count() == 3
                        && part
                            .split(':')
                            .all(|v| v.len() == 2 && v.bytes().all(|c| c.is_ascii_digit()))
                })
        }
        _ => false,
    }
}
pub fn parent_start_markers_match(a: &str, b: &str) -> bool {
    valid_parent_start_marker(a) && a == b
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_PARENT_NONCE", InputType::Text, None),
        Input::new("AMATERAS_PARENT_PID", InputType::Integer, None),
        Input::new("AMATERAS_PARENT_START_MARKER", InputType::Text, None),
        Input::new("DISPLAY", InputType::Text, None),
        Input::new("WAYLAND_DISPLAY", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    DashboardConfig {
        trusted_proxies => [],
    }
    DashCfg {
        replay_coalesce_deltas,
    }
}

pub const ORPHAN_EXIT_CEILING_S: f64 = 10.0;

crate::native::inputs::required! {
    Formats {
        access,
        default_field ["default"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    DashboardConfig {
        trusted_proxies => [],
    }
    DashCfg {
        replay_coalesce_deltas,
    }
}

crate::native::inputs::checks! {
    DashCfg {
        replay_coalesce_deltas_is_not_false ["replay_coalesce_deltas"] ne => false,
    }
}
