//! In multiplexed mode never fall back to process-wide credentials.
use std::collections::HashMap;
pub enum Environment<'a> {
    Process,
    Profile(&'a HashMap<String, String>),
}
pub fn cron_env_setting(scope: Environment<'_>, name: &str, default: &str) -> String {
    match scope {
        Environment::Process => std::env::var(name).ok().filter(|s| !s.is_empty()),
        Environment::Profile(map) => map.get(name).cloned(),
    }
    .unwrap_or_else(|| default.to_owned())
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_CRON_TIMEOUT", InputType::Number, None)]
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_does_not_inherit_process_values() {
        let map = HashMap::from([("key".into(), "".into())]);
        assert_eq!(
            cron_env_setting(Environment::Profile(&map), "PATH", "missing"),
            "missing"
        );
        assert_eq!(
            cron_env_setting(Environment::Profile(&map), "key", "missing"),
            ""
        );
    }
}
