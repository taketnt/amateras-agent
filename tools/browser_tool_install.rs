//! Frozen compatibility surface of an earlier browser installer: there is no agent-browser to warm.

/// Nothing is warmed (there is no agent-browser to warm); always false.
pub fn warm_agent_browser_npx_cache(_timeout: f64) -> bool {
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing_is_warmed() {
        assert!(!super::warm_agent_browser_npx_cache(60.0));
    }
}
