//! Time budgets in seconds shared by the gateway migration plan and its executor.
pub const VERIFY_SECONDS: f64 = 300.0;
pub const RESTART_HANDOFF_SECONDS: f64 = 240.0;
pub const ROLLBACK_VERIFY_SECONDS: f64 = 60.0;

#[cfg(test)]
mod tests {
    #[test]
    fn budgets_in_seconds() {
        assert_eq!(
            (
                super::VERIFY_SECONDS,
                super::RESTART_HANDOFF_SECONDS,
                super::ROLLBACK_VERIFY_SECONDS
            ),
            (300.0, 240.0, 60.0)
        );
    }
}
