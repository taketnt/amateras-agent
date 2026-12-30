//! Explicit frontend policy checks. The launch host owns consent and admission.
use crate::utils::booleans::parse_bool_token;

#[derive(Default)]
pub struct Launch {
    pub safe_mode: bool,
    pub ignore_user_config: bool,
    pub resume: bool,
    pub remote_gateway: bool,
    pub explicit_base_url: bool,
    pub explicit_key: bool,
}

impl Launch {
    pub fn with_environment(mut self, get: impl Fn(&str) -> Option<String>) -> Self {
        let enabled = |name| get(name).as_deref().and_then(parse_bool_token) == Some(true);
        self.safe_mode |= enabled("AMATERAS_SAFE_MODE");
        self.ignore_user_config |= enabled("AMATERAS_IGNORE_USER_CONFIG");
        self.remote_gateway |= get("AMATERAS_TUI_GATEWAY_URL")
            .is_some_and(|s| !s.trim_matches(super::input_sanitize::whitespace).is_empty());
        self
    }

    pub fn bypass_launch(&self) -> bool {
        self.safe_mode || self.ignore_user_config
    }
}

pub fn ensure_launch_provider(
    args: &Launch,
    configured: impl FnOnce() -> bool,
    first_run_setup_guard: impl FnOnce(),
) -> bool {
    if args.bypass_launch()
        || args.resume
        || args.remote_gateway
        || args.explicit_base_url
        || args.explicit_key
        || configured()
    {
        return true;
    }
    first_run_setup_guard();
    false
}

#[derive(Debug, PartialEq)]
pub enum LaunchError {
    Refused,
    MissingModule(String),
    Failed(String),
}

pub trait LaunchHost {
    fn confirm_override(&mut self) -> Result<(), LaunchError>;
    fn launch_from_args(&mut self, args: &Launch) -> Result<i32, LaunchError>;
    fn emit_partial_update_hint(&mut self, module: &str) -> bool;
}

pub fn launch_gateway_chat(args: &Launch, host: &mut dyn LaunchHost) -> Result<i32, LaunchError> {
    let result = if args.bypass_launch() {
        host.launch_from_args(args)
    } else {
        host.confirm_override()
            .and_then(|_| host.launch_from_args(args))
    };
    match result {
        Err(LaunchError::MissingModule(ref name)) if host.emit_partial_update_hint(name) => Ok(1),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_profile_probe_in_safe_mode() {
        let args = Launch::default()
            .with_environment(|k| (k == "AMATERAS_SAFE_MODE").then(|| "yes".into()));
        assert!(ensure_launch_provider(&args, || panic!(), || panic!()));
        let mut guarded = false;
        assert!(!ensure_launch_provider(
            &Launch::default(),
            || false,
            || guarded = true
        ));
        assert!(guarded);
        for args in [
            Launch {
                resume: true,
                ..Default::default()
            },
            Launch {
                explicit_key: true,
                ..Default::default()
            },
            Launch {
                explicit_base_url: true,
                ..Default::default()
            },
            Launch {
                remote_gateway: true,
                ..Default::default()
            },
        ] {
            assert!(ensure_launch_provider(&args, || panic!(), || panic!()));
        }
        let empty = Launch::default()
            .with_environment(|k| (k == "AMATERAS_TUI_GATEWAY_URL").then(|| "\u{1c}".into()));
        assert!(!empty.remote_gateway);
    }

    #[test]
    fn consent_precedes_admission() {
        struct Denied;
        impl LaunchHost for Denied {
            fn confirm_override(&mut self) -> Result<(), LaunchError> {
                Err(LaunchError::Refused)
            }
            fn launch_from_args(&mut self, _: &Launch) -> Result<i32, LaunchError> {
                panic!("unexpected launch")
            }
            fn emit_partial_update_hint(&mut self, _: &str) -> bool {
                false
            }
        }
        assert_eq!(
            launch_gateway_chat(&Launch::default(), &mut Denied),
            Err(LaunchError::Refused)
        );
    }
}
