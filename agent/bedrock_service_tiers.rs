//! Documented Bedrock Responses speed tiers, separate from Converse serviceTier. Support is never
//! inferred from a model family name or a Converse enum.
use serde_json::{json, Value};

pub const BEDROCK_ULTRAFAST_ROUTES: &[(&str, &[&str])] = &[(
    "openai.gpt-6.1-sol",
    &["https://bedrock-mantle.us-east-1.api.aws/openai/v1"],
)];

/// Opt in only to a documented model/endpoint/tier triple; no Priority alias. Requires the
/// resolved URL rather than guessing a region.
pub fn bedrock_fast_mode_overrides(
    model_id: Option<&str>,
    base_url: Option<&str>,
    tier: Option<&str>,
) -> Option<Value> {
    let model_id = model_id.unwrap_or_default();
    let routes = BEDROCK_ULTRAFAST_ROUTES
        .iter()
        .find(|(model, _)| *model == model_id)
        .map_or(&[][..], |(_, routes)| *routes);
    let base_url = base_url.unwrap_or_default().trim_end_matches('/');
    (tier == Some("ultrafast") && routes.contains(&base_url))
        .then(|| json!({"service_tier": "ultrafast"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_documented_triple_opts_in() {
        let url = "https://bedrock-mantle.us-east-1.api.aws/openai/v1/";
        assert_eq!(
            bedrock_fast_mode_overrides(Some("openai.gpt-6.1-sol"), Some(url), Some("ultrafast")),
            Some(json!({"service_tier": "ultrafast"}))
        );
        assert_eq!(
            bedrock_fast_mode_overrides(Some("openai.gpt-6.1-sol"), Some(url), Some("priority")),
            None
        );
        assert_eq!(
            bedrock_fast_mode_overrides(Some("openai.gpt-6.1"), Some(url), Some("ultrafast")),
            None
        );
        assert_eq!(
            bedrock_fast_mode_overrides(Some("openai.gpt-6.1-sol"), None, Some("ultrafast")),
            None
        );
        assert_eq!(
            bedrock_fast_mode_overrides(None, Some(url), Some("ultrafast")),
            None
        );
    }
}
