pub const FIRE_CLAIM_TTL_SECONDS: u64 = 300;
pub const FIRE_CLAIM_SKEW_SECONDS: u64 = 60;
pub const CLAIM_TTL_INACTIVITY_HEADROOM: u64 = 3;
pub const NOT_RUNNABLE_ERROR: &str = "Job is paused/disabled; resume it before running.";
pub fn is_recurring(job: &serde_json::Value) -> bool {
    matches!(job["schedule"]["kind"].as_str(), Some("cron" | "interval"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn recurring_only_for_known_schedules() {
        for kind in ["cron", "interval", "once", ""] {
            assert_eq!(
                is_recurring(&json!({"schedule":{"kind":kind}})),
                matches!(kind, "cron" | "interval")
            )
        }
        assert!(!is_recurring(&json!({})))
    }
}
