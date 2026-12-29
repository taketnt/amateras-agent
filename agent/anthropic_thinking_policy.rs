use super::anthropic_endpoints::{is_claude_platform_endpoint, is_native_anthropic_host};

pub fn claude_family_version(model: &str) -> Option<(String, (u32, u32))> {
    let model = model.trim().to_ascii_lowercase().replace(['_', '.'], "-");
    for (_, tail) in model
        .match_indices("claude-")
        .map(|(i, s)| (i, &model[i + s.len()..]))
    {
        let mut parts = tail.split('-');
        let family = parts.next()?;
        if !matches!(family, "opus" | "sonnet" | "haiku" | "fable" | "mythos") {
            continue;
        }
        let Some(part) = parts.next() else { continue };
        let n = part.bytes().take_while(u8::is_ascii_digit).count();
        let Ok(major) = part[..n].parse() else {
            continue;
        };
        let minor = if n == part.len() {
            parts
                .next()
                .filter(|s| s.len() <= 2 && s.bytes().all(|c| c.is_ascii_digit()))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0)
        } else {
            0
        };
        return Some((family.into(), (major, minor)));
    }
    None
}
pub fn model_preserves_prior_thinking(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    if !lower.contains("claude")
        || lower.match_indices("claude").any(|(i, _)| {
            let suffix = &lower[i + 6..];
            let tail = suffix.strip_prefix(['-', '_', '.']).unwrap_or(suffix);
            tail.starts_with('3') && !tail.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        })
    {
        return false;
    }
    let Some((family, version)) = claude_family_version(model) else {
        return true;
    };
    version
        >= match family.as_str() {
            "opus" => (4, 5),
            "sonnet" => (4, 6),
            "haiku" => (5, 5),
            _ => (5, 0),
        }
}
pub const SIGNED_REPLAY_ROUTES: &[&str] = &["native"];
pub fn anthropic_thinking_route(url: &str, _model: &str) -> &'static str {
    if is_native_anthropic_host(url) || is_claude_platform_endpoint(url) {
        "native"
    } else {
        "third_party"
    }
}
pub fn route_replays_prior_thinking(route: &str, model: &str) -> bool {
    route == "native" && model_preserves_prior_thinking(model)
}
pub fn native_anthropic_preserves_prior_thinking(url: &str, model: &str) -> bool {
    route_replays_prior_thinking(anthropic_thinking_route(url, model), model)
}
