//! User-facing capture notes shared by the cua driver and the tool.

/// Exact capture note for a local macOS window that yielded no pixels and no elements (no probe ran).
pub const MAC_EMPTY_CAPTURE_HINT: &str = "macOS returned no pixels or elements for this window; CuaDriver may be missing Accessibility or Screen Recording permission. Check CuaDriver under System Settings > Privacy & Security > Accessibility and Screen Recording, then run `amateras computer-use doctor`";

#[cfg(test)]
mod tests {
    #[test]
    fn hint_names_the_doctor_command() {
        assert!(super::MAC_EMPTY_CAPTURE_HINT.starts_with("macOS returned no pixels"));
        assert!(super::MAC_EMPTY_CAPTURE_HINT.ends_with("then run `amateras computer-use doctor`"));
    }
}
