use serde_json::Value;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Window,
    Quota,
    Transient,
    Entitlement,
}
impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Quota => "quota",
            Self::Transient => "transient",
            Self::Entitlement => "entitlement",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Window,
            Self::Quota,
            Self::Transient,
            Self::Entitlement,
        ]
        .into_iter()
        .find(|k| k.word() == s)
    }
}
pub fn bench_kind(status: u16, reason: &str, context: &Value) -> Option<Kind> {
    if context["account_window_open"] == true
        || matches!(
            context["unified_status"].as_str(),
            Some("allowed" | "allowed_warning")
        )
    {
        return Some(Kind::Transient);
    }
    if super::credential_pool_timestamps::absolute(&context["reset_at"]).is_some() {
        return Some(Kind::Window);
    }
    if reason == "billing_unverified" {
        return None;
    }
    if status == 402 || matches!(reason, "billing" | "usage_window") {
        return Some(Kind::Quota);
    }
    if status != 429 && !matches!(reason, "rate_limit" | "overloaded") {
        return None;
    }
    let text = format!("{} {}", context["reason"], context["message"]).to_lowercase();
    Some(if super::error_classifier::names_quota_exhaustion(&text) {
        Kind::Quota
    } else {
        Kind::Transient
    })
}
pub fn next_strike(last: Option<f64>, count: u32, now: f64) -> u32 {
    if last.is_some_and(|t| t <= now && now - t < 900.) {
        count.saturating_add(1)
    } else {
        1
    }
}
pub fn ttl(status: u16, reason: &str, kind: Option<Kind>, strikes: u32, sole: bool) -> f64 {
    if status == 401 {
        return 300.;
    }
    if kind == Some(Kind::Transient) {
        let delay = [30_f64, 120., 300.][strikes.clamp(1, 3) as usize - 1];
        return if sole { delay.min(60.) } else { delay };
    }
    if status != 402 && (reason == "billing_unverified" || sole && reason != "billing") {
        60.
    } else {
        3600.
    }
}
