//! CLI and worker exit policy. Worker identity is supplied by the caller.
use crate::native::json_truthy;
use serde_json::Value;
use std::collections::HashSet;

pub const KANBAN_RATE_LIMIT_EXIT_CODE: i32 = 75;
pub const KANBAN_TERMINAL_PROVIDER_EXIT_CODE: i32 = 78;
pub const TRANSIENT_PROVIDER_REASONS: &[&str] = &[
    "rate_limit",
    "upstream_rate_limit",
    "overloaded",
    "server_error",
    "timeout",
];
pub const TERMINAL_PROVIDER_REASONS: &[&str] = &[
    "auth",
    "auth_permanent",
    "model_not_found",
    "ssl_cert_verification",
    "upstream_blocked",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CredentialFlags {
    pub credentials_rate_limited: bool,
    pub credentials_terminal: bool,
}

/// Map the host's exception chain to flags without reading credentials.
/// Each node carries an optional auth verdict and its cause/context indices.
#[derive(Default)]
pub struct Failure {
    pub auth: Option<CredentialFlags>,
    pub cause: Option<usize>,
    pub context: Option<usize>,
}

pub fn credential_failure_flags(chain: &[Failure]) -> CredentialFlags {
    let mut seen = HashSet::new();
    let mut next = Some(0);
    while let Some(index) = next {
        let Some(item) = chain.get(index).filter(|_| seen.insert(index)) else {
            break;
        };
        if let Some(flags) = item.auth {
            return flags;
        }
        next = item.cause.or(item.context);
    }
    CredentialFlags::default()
}

pub fn turn_exit_code(result: &Value, kanban_worker: bool, flags: CredentialFlags) -> i32 {
    turn_exit_code_with(
        result,
        kanban_worker,
        flags,
        TRANSIENT_PROVIDER_REASONS,
        TERMINAL_PROVIDER_REASONS,
    )
}

pub fn turn_exit_code_with(
    result: &Value,
    kanban_worker: bool,
    flags: CredentialFlags,
    transient: &[&str],
    terminal: &[&str],
) -> i32 {
    if !result.is_object() {
        return if kanban_worker && flags.credentials_rate_limited {
            KANBAN_RATE_LIMIT_EXIT_CODE
        } else if kanban_worker && flags.credentials_terminal {
            KANBAN_TERMINAL_PROVIDER_EXIT_CODE
        } else {
            1
        };
    }
    if json_truthy(&result["interrupted"]) {
        return 130;
    }
    if !json_truthy(&result["failed"])
        && !json_truthy(&result["partial"])
        && result["completed"] != false
    {
        return 0;
    }
    let reason = result["failure_reason"].as_str().unwrap_or_default();
    if kanban_worker && transient.contains(&reason) {
        KANBAN_RATE_LIMIT_EXIT_CODE
    } else if kanban_worker && terminal.contains(&reason) {
        KANBAN_TERMINAL_PROVIDER_EXIT_CODE
    } else {
        1
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        completed,
        failed,
        failure_reason,
        interrupted,
        partial,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        failed_or_partial_or_completed ["failed", "partial", "completed"],
    }
}

crate::native::inputs::checks! {
    Result {
        completed_is_false ["completed"] eq => false,
        has_interrupted ["interrupted"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn non_boolean_outcomes_are_not_silent_successes() {
        let code = |row| turn_exit_code(&row, true, CredentialFlags::default());
        assert_eq!(
            code(json!({"failed":"provider error","failure_reason":"timeout"})),
            75
        );
        assert_eq!(code(json!({"partial":[1]})), 1);
        assert_eq!(code(json!({"interrupted":1,"failed":true})), 130);
        assert_eq!(code(json!({"failed":[],"partial":"","completed":0})), 0);
    }

    #[test]
    fn interruptions_take_priority_and_only_workers_use_retry_codes() {
        let code = |row: Value| turn_exit_code(&row, true, CredentialFlags::default());
        assert_eq!(code(json!({})), 0);
        assert_eq!(code(json!({"interrupted":true,"failed":true})), 130);
        assert_eq!(code(json!({"partial":true,"failure_reason":"timeout"})), 75);
        let rejected = json!({"completed":false,"failure_reason":"auth"});
        assert_eq!(
            turn_exit_code(&rejected, false, CredentialFlags::default()),
            1
        );
        assert_eq!(code(rejected), 78);
    }

    #[test]
    fn nested_auth_flags_and_cycles() {
        let mut chain = [Failure {
            context: Some(0),
            ..Failure::default()
        }];
        assert_eq!(credential_failure_flags(&chain), CredentialFlags::default());
        chain[0].auth = Some(CredentialFlags {
            credentials_rate_limited: true,
            credentials_terminal: true,
        });
        let flags = credential_failure_flags(&chain);
        assert_eq!(turn_exit_code(&Value::Null, true, flags), 75);
        assert_eq!(turn_exit_code(&Value::Null, false, flags), 1);
    }
}
