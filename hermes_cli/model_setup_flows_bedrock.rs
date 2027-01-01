//! Bedrock region, profile ranking and local configuration.
use super::{
    model_setup::SetupHost,
    model_setup_flows_common::{ensure_dict_section, field, finish_model},
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const BEDROCK_GEO_PREFIXES: &[&str] = &[
    "us.", "eu.", "ap.", "apac.", "jp.", "ca.", "sa.", "me.", "af.",
];
const RECOMMENDED: &[&str] = &[
    "anthropic.claude-sonnet-4-6",
    "anthropic.claude-opus-4-6",
    "anthropic.claude-haiku-4-5",
    "amazon.nova-pro",
    "amazon.nova-lite",
    "amazon.nova-micro",
    "deepseek.v3",
    "meta.llama4-maverick",
    "meta.llama4-scout",
];

pub fn bedrock_region_geo_prefix(region: &str) -> &'static str {
    let region = region.to_ascii_lowercase();
    if region.starts_with("us_gov") {
        return "us.";
    }
    match region.split_once('-').map(|p| p.0) {
        Some("us") => "us.",
        Some("eu") => "eu.",
        Some("ap") => "ap.",
        Some("ca") => "ca.",
        Some("sa") => "sa.",
        Some("me") => "me.",
        Some("af") => "af.",
        _ => "",
    }
}

pub fn bedrock_model_routable_from_region(model: &str, region: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    let Some(prefix) = BEDROCK_GEO_PREFIXES
        .iter()
        .copied()
        .find(|p| lower.starts_with(*p))
    else {
        return true;
    };
    match bedrock_region_geo_prefix(region) {
        "" => true,
        "ap." => matches!(prefix, "ap." | "apac." | "jp."),
        geo => geo == prefix,
    }
}

fn profile_base(model: &str) -> Option<&str> {
    BEDROCK_GEO_PREFIXES
        .iter()
        .copied()
        .chain(["global."])
        .find_map(|p| model.strip_prefix(p))
}

fn rank(id: &str) -> (u8, usize, bool, &str) {
    let base = profile_base(id).unwrap_or(id);
    let global = id.starts_with("global.");
    if let Some(idx) = RECOMMENDED.iter().position(|p| base.starts_with(*p)) {
        (0, idx, global, id)
    } else {
        (if global { 1 } else { 2 }, 0, false, id)
    }
}

pub fn bedrock_text_model_ids(rows: &[Value], region: &str) -> Vec<String> {
    let mut ids: Vec<_> = rows
        .iter()
        .map(|row| field(row, "id"))
        .filter(|id| {
            let base = profile_base(id).unwrap_or(id).to_ascii_lowercase();
            !id.is_empty()
                && bedrock_model_routable_from_region(id, region)
                && !["stability.", "cohere.embed", "twelvelabs."]
                    .iter()
                    .any(|p| base.starts_with(*p))
                && !["safeguard", "voxtral", "palmyra-vision"]
                    .iter()
                    .any(|p| base.contains(*p))
        })
        .collect();
    let profiles: BTreeSet<_> = ids.iter().filter_map(|id| profile_base(id)).collect();
    ids.retain(|id| profile_base(id).is_some() || !profiles.contains(*id));
    ids.sort_by(|a, b| rank(a).cmp(&rank(b)));
    ids.into_iter().map(str::to_owned).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BedrockAuth {
    Iam,
    LocalBearer,
}

pub fn model_flow_bedrock(
    host: &mut impl SetupHost,
    region: &str,
    selected: &str,
    auth: BedrockAuth,
) -> Result<Value, String> {
    let region = region.trim().to_ascii_lowercase();
    if region.len() > 63
        || !region.starts_with(|c: char| c.is_ascii_lowercase())
        || !region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        || !region
            .rsplit_once('-')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Invalid AWS region".into());
    }
    if !bedrock_model_routable_from_region(selected.trim(), &region) {
        return Err("Model is unavailable in this region".into());
    }
    let (provider, url) = match auth {
        BedrockAuth::Iam => (
            "bedrock",
            format!("https://bedrock-runtime.{region}.amazonaws.com"),
        ),
        BedrockAuth::LocalBearer => (
            "custom",
            format!("https://bedrock-mantle.{region}.api.aws/v1"),
        ),
    };
    finish_model(host, selected, provider, Some(&url), None, |cfg| {
        ensure_dict_section(cfg, "bedrock")?["region"] = json!(region);
        if auth == BedrockAuth::LocalBearer {
            let providers = ensure_dict_section(cfg, "providers")?;
            let entry = ensure_dict_section(providers, "bedrock-mantle")?;
            let map = entry
                .as_object_mut()
                .ok_or("Invalid Mantle configuration")?;
            for k in [
                "api_key",
                "api",
                "key_cmd",
                "api_key_env",
                "extra_headers",
                "headers",
            ] {
                map.remove(k);
            }
            entry["key_env"] = json!("AWS_BEARER_TOKEN_BEDROCK");
            entry["base_url"] = json!(url);
        }
        Ok(())
    })
}

crate::native::inputs::fields! {
    @module option_inputs;
    Providers {
        bedrock_mantle ["bedrock-mantle"],
    }
}

crate::native::inputs::assign! {
    MantleEntry {
        set_base_url ["base_url"],
    }
    Providers {
        set_bedrock_mantle ["bedrock-mantle"],
    }
}

#[cfg(test)]
mod tests {
    use super::super::model_setup_flows_common::tests::Host;
    use super::*;

    #[test]
    fn asia_profiles_shadow_base_and_rank_before_global() {
        let rows = [
            "amazon.nova-pro",
            "global.amazon.nova-pro",
            "jp.amazon.nova-pro",
            "us.amazon.nova-pro",
            "apac.other",
            "stability.x",
        ]
        .map(|id| json!({"id":id}));
        assert_eq!(
            bedrock_text_model_ids(&rows, "ap-northeast-1"),
            vec!["jp.amazon.nova-pro", "global.amazon.nova-pro", "apac.other"]
        );
        assert!(bedrock_model_routable_from_region("eu.model", "unknown"));
        assert!(!bedrock_model_routable_from_region(
            "eu.model",
            "us-gov-west-1"
        ));
    }

    #[test]
    fn bearer_saves_local_reference_only() {
        let mut host = Host(json!({}), 0);
        assert!(model_flow_bedrock(&mut host, "us-west-2/path", "m", BedrockAuth::Iam).is_err());
        model_flow_bedrock(&mut host, "us-west-2", "m", BedrockAuth::LocalBearer).unwrap();
        assert_eq!(
            host.0["providers"]["bedrock-mantle"]["key_env"],
            "AWS_BEARER_TOKEN_BEDROCK"
        );
        assert_eq!(host.0["model"]["provider"], "custom");
        assert_eq!(host.1, 1);
    }
}
