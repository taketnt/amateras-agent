use serde_json::Value;

pub const OUTPUT_BUDGET_HOP_TOKENS: u64 = 32_768;

pub fn output_budget_hops(max_output_tokens: &Value) -> u64 {
    max_output_tokens
        .as_u64()
        .unwrap_or_default()
        .div_ceil(OUTPUT_BUDGET_HOP_TOKENS)
        .max(1)
}

pub fn output_budget_stale_multiplier(api_payload: &Value) -> u64 {
    output_budget_hops(&api_payload["extra_body"]["max_output_tokens"])
}
