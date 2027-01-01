//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "browser-use",
    {
      "name": "browser_exec",
      "description": "Use the connected browser session and pre-imported browser helpers. Requires the browser-use host.",
      "parameters": {
        "type": "object",
        "properties": {
          "code": {
            "type": "string",
            "description": "Python using the pre-imported browser helpers."
          },
          "session": {
            "type": "string",
            "description": "Named isolated browser session — its own daemon and (on cloud backends) own browser, so concurrent tasks don't share tabs. Reuse the same name on every related call; omit for the shared default session."
          },
          "timeout_s": {
            "type": "integer",
            "default": 300,
            "description": "Max seconds to wait for the code to finish.",
            "maximum": 1800
          }
        },
        "required": [
          "code"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "browser_exec",
            icon: "🌐",
            compatibility: &["local"],
            handler_checked: &[],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("BH_AGENT_WORKSPACE", InputType::Text, None),
        Input::new("BU_NAME", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    BrowserCfg {
        use_gateway,
        cloud_provider,
    }
}

crate::native::records::snapshot! {
    pub struct CodeUrlVerdict {
        blocked: Option<String>,
        local_sidecar: bool,
    }
}

pub const ORDERED_HARNESS_PASSTHROUGH_KEYS: &[&str] = &["BROWSER_USE_API_KEY"];

crate::native::patterns::compiled!(SESSION_PATTERN, r#"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$"#);

crate::native::patterns::compiled!(TASK_ID_SAFE_PATTERN, r#"[^A-Za-z0-9._-]+"#);

crate::native::patterns::compiled!(
    IMAGE_PATH_PATTERN,
    r#"(?i)((?:[A-Za-z]:[\\/]|/)[^\s\"']+?\.(?:png|jpe?g|webp))"#
);

crate::native::patterns::compiled!(URL_PATTERN, r#"(?i)https?://[^\s'\"\\)]+"#);

crate::native::inputs::fields! {
    Args {
        code => "",
        local => false,
        session => "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Session {
        fallback_from_cloud,
        fallback_reason,
        features || {},
        shared_profile,
    }
}

pub const DEFAULT_TIMEOUT_S: usize = 300;
pub const MIN_TIMEOUT_S: usize = 5;
pub const MAX_TIMEOUT_S: usize = 1800;
pub const STDERR_CAP_CHARS: usize = 4000;
pub const POST_KILL_DRAIN_S: f64 = 10.0;
pub const OWN_DURING_CALL_S: f64 = 0.5;

crate::native::inputs::fields! {
    @module runtime_inputs;
    BrowserCfg {
        cloud_provider || "",
    }
    Features {
        lightpanda,
        real_profile,
    }
}

crate::native::inputs::required! {
    Dispatched {
        error_result,
        proc,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Dispatched {
        error_result ["error_result"],
        proc ["proc"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Guard {
        user_approved_or_smart_approved ["user_approved", "smart_approved"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    BrowserCfg {
        use_gateway,
    }
    Guard {
        approved => false,
        message || "browser_exec blocked by approval guard.",
        smart_approved,
        user_approved,
        user_summary,
    }
    Kw {
        task_id,
    }
}

crate::native::inputs::assign! {
    Overrides {
        set_parameters ["parameters"],
    }
    Props {
        set_local ["local"],
    }
    Result {
        set_screenshot_path ["screenshot_path"],
        set_session ["session"],
        set_stderr ["stderr"],
        set_workspace ["workspace"],
    }
}

crate::native::inputs::checks! {
    Features {
        has_real_profile ["real_profile"] truthy,
    }
    Guard {
        has_user_approved ["user_approved"] truthy,
    }
    Session {
        has_fallback_from_cloud ["fallback_from_cloud"] truthy,
        has_shared_profile ["shared_profile"] truthy,
    }
}

crate::native::inputs::normalized! {
    BrowserCfg {
        cloud_provider_strip_lower ["cloud_provider"] trim_lower true true => "",
    }
}
