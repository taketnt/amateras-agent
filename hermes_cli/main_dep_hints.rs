//! Guidance for declared dependencies. No installation or security-policy changes.
pub fn missing_optional_deps_message(surface: &str, what: &str, _extra: &str) -> String {
    format!(
        "The {surface} can't start: {what} are missing from this install.\n\
         Check the declared dependencies for this installation.\n\
         Repair damaged dependencies before restarting Amateras."
    )
}

pub fn smart_app_control_block_message(error: &str) -> Option<String> {
    if !error.contains("DLL load failed") || !error.contains("_ssl") {
        return None;
    }
    Some(format!(
        "✗ Windows application control may have blocked the embedded Python runtime.\n\n\
         Python's SSL module (_ssl) could not be loaded.\n  {error}\n\n\
         Reinstalling packages cannot resolve an application policy block.\n\
         Contact your IT administrator to review Smart App Control or Application Control.\n\
         Use an approved system runtime where supported, or use the Amateras CLI or gateway.\n\n\
         See https://aka.ms/smartappcontrol for Windows Smart App Control details."
    ))
}

crate::native::inputs::selectors! {
    @module membership;
    Message {
        ssl ["_ssl"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_specific_failure_matches() {
        assert!(smart_app_control_block_message("missing _ssl").is_none());
        assert!(smart_app_control_block_message("DLL load failed: other").is_none());
        let error = "DLL load failed while importing _ssl";
        assert!(smart_app_control_block_message(error)
            .unwrap()
            .contains(error));
        let msg = missing_optional_deps_message("CLI", "plugins", "");
        assert!(msg.contains("CLI") && msg.contains("plugins"));
    }
}
