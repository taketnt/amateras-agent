//! Profile approval policy and the narrower per-chat preapproved-only switch.
use crate::approval::{context::normalize_approval_mode, preapproved};
use serde_json::Value;

pub const VALID_APPROVAL_MODES: [&str; 3] = ["manual", "smart", "off"];
pub const CHAT_APPROVAL_MODE: &str = "preapproved";
const USAGE: &str = "Usage: /approvals [manual|smart|off|preapproved]";

#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalModeResult {
    pub ok: bool,
    pub mode: &'static str,
    pub changed: bool,
    pub message: String,
}

/// Read the effective guard setting, including managed overrides, on each call.
pub trait ApprovalProfile {
    fn effective_mode(&self) -> Value;
    fn bypass_active(&self, session: &str) -> bool;
    fn save_mode(&mut self, mode: &str) -> Result<(), String>;
}

pub fn run_approval_mode_command(
    host: &mut impl ApprovalProfile,
    requested: Option<&str>,
    session: &str,
) -> ApprovalModeResult {
    let current = normalize_approval_mode(&host.effective_mode());
    let requested = requested.unwrap_or_default().trim().to_ascii_lowercase();
    let mut reply = ApprovalModeResult {
        ok: true,
        mode: current,
        changed: false,
        message: format!("Approval mode: {current} (persistent profile setting)."),
    };
    let active = !session.is_empty() && preapproved::is_active(session);
    if requested.is_empty() {
        if active {
            let count = preapproved::skipped(session).total;
            reply.message.push_str(&format!("\nThis chat: preapproved-only ({count} skipped so far). /approvals {current} ends it."));
        }
        return reply;
    }
    if requested == CHAT_APPROVAL_MODE {
        if session.is_empty() {
            reply.ok = false;
            reply.message = "Preapproved-only needs an active chat.".into();
        } else if current == "off" || host.bypass_active(session) {
            reply.ok = false;
            reply.message = "Approvals are bypassed for this chat (--yolo, /yolo or approvals.mode: off), so preapproved-only cannot take effect. Turn the bypass off first.".into();
        } else {
            reply.mode = CHAT_APPROVAL_MODE;
            reply.changed = preapproved::enable(session);
            reply.message = if reply.changed {
                format!("This chat now runs only preapproved actions: anything that would ask you is refused at once and listed as skipped. Profile setting unchanged ({current}). /approvals {current} ends it.")
            } else {
                let count = preapproved::skipped(session).total;
                format!("This chat already runs only preapproved actions ({count} skipped so far). /approvals {current} ends it.")
            };
        }
        return reply;
    }
    if !VALID_APPROVAL_MODES.contains(&requested.as_str()) {
        reply.ok = false;
        reply.message = USAGE.into();
        return reply;
    }
    if !active || requested != current {
        if let Err(detail) = host.save_mode(&requested) {
            reply.ok = false;
            reply.message = if detail.is_empty() {
                "Approval mode is managed and cannot be changed.".into()
            } else {
                detail
            };
            return reply;
        }
        let effective = normalize_approval_mode(&host.effective_mode());
        reply.mode = effective;
        if requested != effective {
            reply.ok = false;
            reply.message = format!(
                "Approval mode remains {effective}; the requested value did not become effective."
            );
            return reply;
        }
        reply.changed = current != effective;
        reply.message = format!("Approval mode: {effective} (persistent profile setting).");
    }
    if active {
        let report = preapproved::format_skipped(&preapproved::disable(session));
        reply.changed = true;
        reply.message.push_str(&format!(
            "\nPreapproved-only is off for this chat.\n{report}"
        ));
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Profile {
        mode: Value,
        writes: usize,
        managed: bool,
    }
    impl ApprovalProfile for Profile {
        fn effective_mode(&self) -> Value {
            self.mode.clone()
        }
        fn bypass_active(&self, key: &str) -> bool {
            key == "bypass"
        }
        fn save_mode(&mut self, value: &str) -> Result<(), String> {
            self.writes += 1;
            if !self.managed {
                self.mode = Value::from(value);
            }
            Ok(())
        }
    }
    #[test]
    fn managed_profile_can_exit_without_a_write() {
        let mut p = Profile {
            mode: Value::from("manual"),
            writes: 0,
            managed: true,
        };
        let key = "mode-managed-96";
        assert!(run_approval_mode_command(&mut p, Some("preapproved"), key).changed);
        assert!(!run_approval_mode_command(&mut p, Some("smart"), key).ok);
        assert!(preapproved::is_active(key));
        assert!(run_approval_mode_command(&mut p, Some("manual"), key).changed);
        assert!(!preapproved::is_active(key));
        assert_eq!(p.writes, 1);
    }
    #[test]
    fn bypass_and_bad_modes_never_activate() {
        let mut p = Profile {
            mode: Value::from("smart"),
            writes: 0,
            managed: false,
        };
        assert!(!run_approval_mode_command(&mut p, Some("preapproved"), "bypass").ok);
        assert!(!run_approval_mode_command(&mut p, Some("always"), "").ok);
        assert!(run_approval_mode_command(&mut p, Some(" OFF "), "").changed);
        assert!(!run_approval_mode_command(&mut p, Some("preapproved"), "mode-off-96").ok);
        assert_eq!(p.writes, 1);
    }
}
