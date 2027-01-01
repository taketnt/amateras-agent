use super::{i18n_layers::Catalog, review_signals::ReviewSignals};
pub fn classify_review_result(catalog: &Catalog, lang: &str, actions: &[String]) -> ReviewSignals {
    let label = |key: &str| {
        catalog
            .t(
                lang,
                &format!("display.review.label.{key}"),
                &Default::default(),
            )
            .to_lowercase()
    };
    let labels = [label("skill"), label("memory"), label("user")];
    let mut done = ReviewSignals::default();
    for line in actions {
        let text = line
            .trim_start()
            .trim_start_matches('📝')
            .trim_start()
            .to_lowercase();
        done.skills |= text.starts_with("skill") || text.starts_with(&labels[0]);
        done.memory |= text.starts_with("memory")
            || text.starts_with("user profile")
            || text.starts_with(&labels[1])
            || text.starts_with(&labels[2]);
    }
    done
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_SESSION_SOURCE", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ReviewForkState {
        review_agent: serde_json::Value => null,
        review_messages: Vec<serde_json::Map<String, serde_json::Value>> => [],
        review_usage: std::collections::BTreeMap<String, serde_json::Value> => {},
        store: serde_json::Value => null,
    }
}

crate::native::failure::named! {
    ReviewMediaUnsupported: ["ValueError", "Exception"],
}

pub const ORDERED_NATIVE_MEDIA_KINDS: &[&str] = &["image", "audio", "video"];

pub const ORDERED_USAGE_COUNTERS: &[&str] = &[
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "reasoning_tokens",
    "api_calls",
];

crate::native::inputs::fields! {
    Args {
        operations || [],
    }
    Msg {
        content,
        role,
        tool_call_id,
        tool_calls => [],
    }
    Usage {
        base_url,
        estimated_cost_usd,
        model,
        provider,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        change ["_change"],
        operations_applied,
        proposal_staged,
        results,
        staged,
        success,
        target => "",
    }
    Result {
        action,
        completed,
        file_path,
        name,
        success,
    }
    Task {
        enabled,
    }
}

pub const BACKGROUND_REVIEW_CANCEL_TIMEOUT_SECONDS: f64 = 2.0;
pub const BACKGROUND_WORK_WAIT_SECONDS: f64 = 120.0;
pub const BACKGROUND_WORK_POLL_SECONDS: f64 = 0.1;
pub const REVIEW_MAX_ITERATIONS: usize = 16;
pub const REVIEW_MAX_INPUT_TOKENS_CAP: usize = 600_000;
pub const REVIEW_INPUT_CONTEXT_FRACTION: f64 = 0.75;
pub const REVIEW_MAX_INPUT_TOKENS_FALLBACK: usize = 120_000;
pub const FROZEN_TOOL_SNAPSHOT_GENERATION: usize = 2_147_483_647;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        action => "",
        name => "",
        new_string => "",
        old_string => "",
        operations,
        target => "",
        tool,
    }
    ParentRuntime {
        api_mode || null,
        base_url || null,
    }
}

crate::native::inputs::required! {
    Change {
        description,
    }
    Data {
        message,
    }
    Msg {
        content,
    }
    Natives {
        audio,
        image,
        video,
    }
    Result {
        file_path,
        name,
    }
    Rt {
        command,
        max_tokens,
    }
    Session {
        running,
    }
    Task {
        max_input_tokens,
    }
    Tool {
        function,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        results ["results"],
    }
    Lower {
        add_field ["add"],
        created ["created"],
        updated ["updated"],
    }
    ReviewWhitelist {
        memory ["memory"],
        skill_manage ["skill_manage"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Aux {
        background_review => {},
    }
    Change {
        description,
        new_field ["new"] => "",
        old => "",
    }
    Fn {
        name => "",
    }
    Modes {
        audio,
    }
    Op {
        action => "",
    }
    Rt {
        api_mode || "",
        args || [],
        command,
        max_tokens,
        routed,
    }
    Tc {
        id,
    }
}

crate::native::inputs::edits! {
    Counts {
        pop_api_calls remove ["api_calls"],
    }
}

crate::native::inputs::assign! {
    Kwargs {
        set_max_tokens ["max_tokens"],
        set_prefill_messages ["prefill_messages"],
        set_reasoning_config ["reasoning_config"],
    }
    Modes {
        set_image ["image"],
    }
}

crate::native::inputs::checks! {
    Data {
        has_operations_applied ["operations_applied"] truthy,
        has_staged ["staged"] truthy,
    }
    Detail {
        tool_is_skill_manage ["tool"] eq => "skill_manage",
    }
    Modes {
        audio_is_native ["audio"] eq => "native",
    }
    Msg {
        role_is_not_assistant ["role"] ne => "assistant",
    }
    Result {
        success_is_not_true ["success"] ne => true,
    }
}
