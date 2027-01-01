//! Profile operations on an authorized multiplex host.
use super::gateway_lifecycle_guards::{
    refuse_while_sessions_live, Decision, LifecycleHost, Options,
};
use crate::gateway::control_socket::query_gateway_control_response;
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const SETTLE: Duration = Duration::from_secs(30);

pub fn ack_confirmed(answer: &Value, key: &str, name: &str) -> bool {
    !name.is_empty()
        && answer[key] == name
        && (answer["error"].is_null() || answer["error"] == "" || answer["error"] == false)
}

pub fn ack_failure(answer: &Value) -> &str {
    if !answer.is_object() {
        return "host control socket did not answer";
    }
    answer["error"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("host operation is still pending")
}

pub fn settle_pending(
    settle: Duration,
    mut request: impl FnMut(bool, Duration) -> Option<Value>,
) -> Value {
    let timeout = Duration::from_secs(8);
    let mut answer = request(false, timeout).unwrap_or_default();
    let start = Instant::now();
    while answer["pending"] == true && answer["follow"] == true && answer["error"].is_null() {
        let left = settle.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        let Some(next) = request(true, timeout.min(left)) else {
            break;
        };
        answer = next;
    }
    answer
}

pub trait ProfileHost: LifecycleHost {
    /// Under the profile lock, verify identity and change the local park marker.
    fn set_parked(&self, home: &Path, profile: &str, parked: bool) -> Result<(), String>;
}

#[derive(PartialEq, Debug)]
pub enum ResultState {
    Independent,
    Deferred,
    Refused(Vec<String>),
    Confirmed,
    Pending(String),
}

pub struct Profile<'a> {
    pub root: &'a Path,
    pub name: &'a str,
    pub standalone: bool,
    pub parked: bool,
    pub independent_process: bool,
    pub served: bool,
}

pub fn profile_lifecycle(
    host: &impl ProfileHost,
    profile: &Profile<'_>,
    command: &str,
    options: &Options<'_>,
) -> Result<ResultState, String> {
    let name = profile.name;
    if profile.standalone
        || profile.independent_process
        || options.all
        || name == "default"
        || !matches!(command, "start" | "stop" | "restart")
    {
        return Ok(ResultState::Independent);
    }
    if options.profile != Some(name)
        || name.is_empty()
        || name.starts_with('.')
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
        || !host.owns_service(profile.root)
        || !host.authorize(profile.root, command, Some(name))
    {
        return Err("permission_denied".into());
    }
    let send = |verb: &str| {
        settle_pending(SETTLE, |follow, timeout| {
            if !host.authorize(profile.root, verb, Some(name)) {
                return None;
            }
            let mut params = json!({"name":name});
            if follow {
                params["follow"] = json!(true);
            }
            query_gateway_control_response(verb, &params, timeout, |bytes, t| {
                host.exchange(profile.root, bytes, t)
            })
            .0
        })
    };
    if command == "start" || (command == "restart" && profile.parked) {
        if !profile.parked {
            return Ok(ResultState::Independent);
        }
        host.set_parked(profile.root, name, false)?;
    } else {
        if !profile.served {
            return Ok(ResultState::Independent);
        }
        match refuse_while_sessions_live(host, &[profile.root.to_owned()], command, options) {
            Decision::Deferred => return Ok(ResultState::Deferred),
            Decision::Refused(lines) => return Ok(ResultState::Refused(lines)),
            Decision::Proceed(_) => {}
        }
        if command == "stop" {
            host.set_parked(profile.root, name, true)?;
        }
        let reply = send("unserve-profile");
        if !ack_confirmed(&reply, "unserved", name) {
            return Ok(ResultState::Pending(ack_failure(&reply).into()));
        }
        if command == "stop" {
            return Ok(ResultState::Confirmed);
        }
    }
    let reply = send("serve-profile");
    if ack_confirmed(&reply, "served", name) {
        Ok(ResultState::Confirmed)
    } else {
        Ok(ResultState::Pending(ack_failure(&reply).into()))
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        kind,
        start_time,
    }
}

pub const SETTLE_SECONDS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        follow,
        pending,
    }
}

crate::native::inputs::checks! {
    Answer {
        has_error ["error"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_is_followed_without_resubmitting_the_mutation() {
        let mut flags = vec![];
        let answer = settle_pending(SETTLE, |follow, _| {
            flags.push(follow);
            Some(if follow {
                json!({"served":"work"})
            } else {
                json!({"pending":true,"follow":true})
            })
        });
        assert_eq!(flags, [false, true]);
        assert!(ack_confirmed(&answer, "served", "work"));
        assert!(!ack_confirmed(&answer, "served", "other"));
    }

    #[test]
    fn unanswered_follow_is_not_confirmation() {
        let answer = settle_pending(SETTLE, |follow, _| {
            (!follow).then(|| json!({"pending":true,"follow":true}))
        });
        assert!(!ack_confirmed(&answer, "unserved", "work"));
        assert_eq!(
            ack_failure(&Value::Null),
            "host control socket did not answer"
        );
    }
}
