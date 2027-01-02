#[derive(Default, Clone, Debug)]
pub struct RouteAttemptTally {
    pub route_visit: Option<u64>,
    pub count: u64,
}
impl RouteAttemptTally {
    pub fn record(&mut self, route_visit: u64) -> u64 {
        if self.route_visit != Some(route_visit) {
            self.route_visit = Some(route_visit);
            self.count = 0;
        }
        self.count = self.count.saturating_add(1);
        self.count
    }
}
#[derive(Default, Clone, Debug)]
pub struct TurnRetryState {
    pub codex_auth_retry_attempted: bool,
    pub anthropic_auth_retry_attempted: bool,
    pub nous_auth_retry_attempted: bool,
    pub nous_paid_entitlement_refresh_attempted: bool,
    pub welcome_model_switch_attempted: bool,
    pub welcome_route_heal_attempted: bool,
    pub provider_auth_refresh_attempted: bool,
    pub provider_stale_refresh_attempted: bool,
    pub vertex_auth_retry_attempted: bool,
    pub thinking_sig_retry_attempted: bool,
    pub invalid_encrypted_content_retry_visit: Option<u64>,
    pub native_compaction_reject_retry_visit: Option<u64>,
    pub image_shrink_retry_attempted: bool,
    pub audio_too_large_retry_attempted: bool,
    pub payload_image_shrink_attempts: u64,
    pub multimodal_tool_content_retry_attempted: bool,
    pub reasoning_mandatory_retry_visit: Option<u64>,
    pub reasoning_clamp_visit: Option<u64>,
    pub reasoning_clamp_drop_visit: Option<u64>,
    pub oauth_1m_beta_retry_attempted: bool,
    pub llama_cpp_grammar_retry_attempted: bool,
    pub primary_recovery_attempted: bool,
    pub has_retried_429: bool,
    pub affordable_402_clamp_attempted: bool,
    pub auth_failover_attempted: bool,
    pub auto_recovery_cycles_used: u64,
    pub offline_waited_s: f64,
    pub restart_with_compressed_messages: bool,
    pub restart_with_length_continuation: bool,
    pub restart_with_rebuilt_messages: bool,
    pub restart_with_redirected_messages: bool,
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    RouteAttemptTally {
        route_visit => null,
        count => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tally_restarts_on_a_new_route_visit() {
        let mut tally = RouteAttemptTally::default();
        assert_eq!(
            (tally.record(1), tally.record(1), tally.record(2)),
            (1, 2, 1)
        );
        assert_eq!(tally.route_visit, Some(2));
        let state = TurnRetryState::default();
        assert!(!state.nous_auth_retry_attempted && !state.affordable_402_clamp_attempted);
        assert_eq!(
            (state.payload_image_shrink_attempts, state.offline_waited_s),
            (0, 0.0)
        );
        assert_eq!(state.reasoning_clamp_visit, None);
    }
}
