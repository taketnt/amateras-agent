//! Profile-local authentication events. No credential payloads or terminal commands are replayed.
use crate::providers::ADOPTED_PROVIDERS;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct ProviderAuthNoticeTrack {
    pub entries: BTreeMap<String, Value>,
    pub last_checked_at: BTreeMap<String, f64>,
}

pub fn provider_auth_entry_key(provider: &str, profile: Option<&str>) -> String {
    format!("{}\0{provider}", profile.unwrap_or_default().trim())
}

pub fn provider_auth_notice_key(provider: &str, profile: Option<&str>) -> String {
    match profile.unwrap_or_default().trim() {
        "" => format!("provider.auth.{provider}"),
        name => format!("provider.auth.{name}.{provider}"),
    }
}

fn normalized(v: &Value) -> String {
    v.as_str().unwrap_or_default().trim().to_ascii_lowercase()
}

fn label(id: &str) -> &'static str {
    match id {
        "anthropic" => "Anthropic",
        "openai-codex" => "OpenAI Codex",
        "azure-foundry" => "Azure Foundry",
        "openrouter" => "OpenRouter",
        "bedrock" => "AWS Bedrock",
        "vertex" => "Google Vertex AI",
        "custom" => "Custom",
        crate::directsdk::ID => "Claude Subscription DirectSDK",
        _ => "Provider",
    }
}

pub fn apply_provider_auth_event(
    track: &mut ProviderAuthNoticeTrack,
    event: &Value,
) -> (bool, Option<Value>) {
    let provider = normalized(&event["provider"]);
    let status = normalized(&event["status"]);
    let profile = event["profile"].as_str().unwrap_or_default().trim();
    if (!ADOPTED_PROVIDERS.contains(&provider.as_str()) && provider != crate::directsdk::ID)
        || !matches!(status.as_str(), "healthy" | "stale" | "absent")
        || profile.chars().any(char::is_control)
    {
        return (false, None);
    }
    let key = provider_auth_entry_key(&provider, Some(profile));
    let ts = event["checked_at"].as_f64().unwrap_or_default();
    if ts != 0.0 {
        if ts < track.last_checked_at.get(&key).copied().unwrap_or_default() {
            return (false, None);
        }
        track.last_checked_at.insert(key.clone(), ts);
    }
    if status == "absent" {
        return (track.entries.remove(&key).is_some(), None);
    }
    let reason = match normalized(&event["reason"]).as_str() {
        "probe_unreachable" => "probe_unreachable",
        "expired" => "expired",
        "revoked" => "revoked",
        _ => "",
    };
    let detail = match event["detail"].as_str().unwrap_or_default().trim() {
        "timeout" => "timeout",
        "offline" => "offline",
        "expired" => "expired",
        _ => "",
    };
    let entry = json!({"provider":provider,"profile":profile,"provider_label":label(&provider),
        "status":status,"reason":reason,"detail":detail,"checked_at":ts});
    let prev = track.entries.insert(key, entry.clone());
    let changed = prev.as_ref().is_none_or(|p| {
        ["status", "reason", "detail"]
            .iter()
            .any(|field| p[*field] != entry[*field])
    });
    let restored = status == "healthy" && prev.is_some_and(|p| p["status"] == "stale");
    (changed, restored.then_some(entry))
}

pub fn format_stale_cli_notice(entry: &Value) -> String {
    let name = label(&normalized(&entry["provider"]));
    let detail = match entry["detail"].as_str() {
        Some(s @ ("offline" | "timeout" | "expired")) => format!(" ({s})"),
        _ => String::new(),
    };
    if normalized(&entry["reason"]) == "probe_unreachable" {
        format!("⚠ {name} verification unavailable{detail}. Retry Refresh when back online.")
    } else {
        format!("⚠ {name} OAuth expired{detail}. Sign in again to reconnect.")
    }
}

pub fn format_restored_cli_notice(entry: &Value) -> String {
    format!(
        "✓ {} OAuth reconnected.",
        label(&normalized(&entry["provider"]))
    )
}

crate::native::records::record! {
    ProviderAuthNoticeTrack {
        entries => {},
        last_checked_at => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_are_deduplicated_and_profile_scoped() {
        let mut track = ProviderAuthNoticeTrack::default();
        let mut event = json!({"provider":"Anthropic","profile":"one","status":"stale",
            "detail":"untrusted","checked_at":10,"cli_command":"untrusted"});
        assert!(apply_provider_auth_event(&mut track, &event).0);
        assert!(!apply_provider_auth_event(&mut track, &event).0);
        assert!(!track
            .entries
            .values()
            .next()
            .unwrap()
            .to_string()
            .contains("untrusted"));
        event["status"] = json!("healthy");
        event["profile"] = json!("two");
        assert!(apply_provider_auth_event(&mut track, &event).1.is_none());
        event["profile"] = json!("one");
        event["checked_at"] = json!(8);
        assert!(!apply_provider_auth_event(&mut track, &event).0);
        event["checked_at"] = json!(11);
        assert!(apply_provider_auth_event(&mut track, &event).1.is_some());
        event["status"] = json!("absent");
        assert!(apply_provider_auth_event(&mut track, &event).0);
        assert_eq!(track.entries.len(), 1);
    }
}
