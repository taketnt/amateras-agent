//! Local model metadata and output budgeting for Vertex. No Google account setup.
pub use crate::agent::{
    gemini_model_family::*,
    gemini_urls::*,
    reasoning_effort::{bare_gemini_model_id, gemini_thinking_config, gemini_top_thinking_level},
};

pub fn lookup_exports(key: &str) -> Option<&'static str> {
    match key {
        "DEFAULT_GEMINI_BASE_URL"
        | "VERTEX_EXPRESS_BASE_URL"
        | "gemini_accepts_parameters_json_schema"
        | "is_gemini_openai_compat_base_url"
        | "is_gemini_studio_base_url"
        | "is_native_gemini_base_url"
        | "is_vertex_express_base_url"
        | "normalize_gemini_base_url" => Some("agent.gemini_urls"),
        "GEMINI_DEFAULT_MAX_OUTPUT_TOKENS"
        | "build_gemini_thinking_config"
        | "effective_gemini_max_output_tokens"
        | "gemini_requires_tool_call_ids"
        | "gemini_sampling_deprecated"
        | "gemini_uses_thinking_level"
        | "gemini_version"
        | "normalize_gemini_thinking_config"
        | "snake_case_gemini_thinking_config"
        | "thinking_requests_output_headroom" => Some("agent.gemini_model_family"),
        "OUTPUT_BUDGET_HOP_TOKENS" | "output_budget_hops" | "output_budget_stale_multiplier" => {
            Some("agent.output_budget_timeout")
        }
        "bare_gemini_model_id" | "gemini_thinking_config" | "gemini_top_thinking_level" => {
            Some("agent.reasoning_effort")
        }
        _ => None,
    }
}
