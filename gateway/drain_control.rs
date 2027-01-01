//! Drain requests persist across gateway restarts within the same machine epoch.
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        LazyLock,
    },
};
pub const RESTART_WAIT_REASON: &str = "restart_wait";
pub const DRAIN_REQUEST_MAX_AGE_SECONDS: i64 = 3600;
pub const DRAIN_REQUEST_VERB: &str = "drain-request";
pub const DRAIN_CANCEL_VERB: &str = "drain-cancel";
pub fn open_restart_wait(descriptor: &mut Value) {
    if descriptor.is_object()
        && descriptor["drain_reason"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    {
        descriptor["drain_reason"] = json!(RESTART_WAIT_REASON);
    }
}
pub fn restart_wait_open(draining: bool, running: bool, descriptor: &Value) -> bool {
    draining && running && descriptor["drain_reason"] == RESTART_WAIT_REASON
}
pub fn restart_wait_read(open: bool, method: &str, path: &str) -> bool {
    if !open || method != "GET" {
        return false;
    }
    if matches!(
        path,
        "/api/health"
            | "/api/status"
            | "/api/actions/hermes-update/status"
            | "/api/hermes/update/active-work"
            | "/api/profiles/sessions"
            | "/api/profiles/sessions/sidebar"
    ) {
        return true;
    }
    let Some(rest) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        [id] | [id, "timeline" | "messages"] => !id.is_empty(),
        [id, "messages", n] => {
            !id.is_empty()
                && (*n == "around" || (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        }
        _ => false,
    }
}
pub fn ws_method_refused_while_draining(draining: bool, method: &str) -> bool {
    draining
        && !matches!(
            method,
            "ping"
                | "runtime.describe"
                | "session.resume"
                | "session.detach"
                | "session.events.since"
                | "session.info"
                | "session.list"
                | "prompt.submit"
                | "prompt.receipt"
                | "session.interrupt"
                | "approval.pending"
                | "approval.received"
                | "approval.respond"
                | "clarify.respond"
                | "clarify.lock"
                | "client.hello"
                | "client.capabilities"
                | "client.activity"
        )
}
pub fn current_instantiation_epoch() -> &'static str {
    static EPOCH: LazyLock<String> = LazyLock::new(|| {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        let stat = fs::read_to_string("/proc/1/stat").unwrap_or_default();
        let start = stat
            .rsplit_once(')')
            .and_then(|(_, s)| s.split_whitespace().nth(19))
            .unwrap_or_default();
        if boot.trim().is_empty() && start.is_empty() {
            String::new()
        } else {
            format!("{}:{start}", boot.trim())
        }
    });
    &EPOCH
}
pub fn drain_request_path(home: &Path) -> PathBuf {
    home.join(".drain_request.json")
}
pub fn read_drain_request(home: &Path) -> Option<Value> {
    let s = fs::read_to_string(drain_request_path(home)).ok()?;
    Some(
        serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}'))
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({})),
    )
}
fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
fn expired(stamp: &str) -> bool {
    crate::cron::jobs_time::parse_aware(stamp)
        .is_some_and(|t| now() - t > DRAIN_REQUEST_MAX_AGE_SECONDS as f64)
}
fn active_drain_body(home: &Path) -> Option<Value> {
    let body = read_drain_request(home)?;
    let epoch = current_instantiation_epoch();
    let marker = body["epoch"].as_str().unwrap_or_default();
    if (!epoch.is_empty() && !marker.is_empty() && epoch != marker)
        || body["requested_at"].as_str().is_some_and(expired)
    {
        None
    } else {
        Some(body)
    }
}
pub fn drain_requested(home: &Path) -> bool {
    active_drain_body(home).is_some()
}
pub fn drain_notification_suppressed(home: &Path) -> bool {
    active_drain_body(home).is_some_and(|v| v["suppress_notification"] == true)
}
pub fn write_drain_request(home: &Path, principal: &str, suppress: bool) -> io::Result<Value> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = crate::cron::jobs_time::utc_iso(now());
    let payload = json!({"action":"drain","requested_at":stamp,"principal":principal,"epoch":current_instantiation_epoch(),"suppress_notification":suppress});
    fs::create_dir_all(home)?;
    let tmp = home.join(format!(
        ".drain.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.create_new(true).write(true).open(&tmp)?;
    let result = (|| {
        file.write_all(payload.to_string().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, drain_request_path(home))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result?;
    Ok(payload)
}
pub fn clear_drain_request(home: &Path) -> bool {
    fs::remove_file(drain_request_path(home)).is_ok()
}
pub fn drain_control(home: &Path, verb: &str, params: &Value, peer: &str) -> io::Result<Value> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid drain control parameters",
        )
    };
    let map = params.as_object().ok_or_else(invalid)?;
    if !matches!(verb, DRAIN_REQUEST_VERB | DRAIN_CANCEL_VERB)
        || map.keys().any(|k| {
            k != "principal" && (verb != DRAIN_REQUEST_VERB || k != "suppress_notification")
        })
    {
        return Err(invalid());
    }
    let principal = match map.get("principal") {
        Some(v) => {
            let s = v.as_str().ok_or_else(invalid)?;
            if s.chars().any(char::is_control) || !(1..=128).contains(&s.trim().chars().count()) {
                return Err(invalid());
            }
            s.trim()
        }
        None if peer.is_empty() => "drain-control",
        None => peer,
    };
    if verb == DRAIN_CANCEL_VERB {
        return Ok(json!({"ok":true,"action":"cancel","was_draining":clear_drain_request(home)}));
    }
    let suppress = map
        .get("suppress_notification")
        .map(|v| v.as_bool().ok_or_else(invalid))
        .transpose()?
        .unwrap_or(false);
    let payload = write_drain_request(home, principal, suppress)?;
    Ok(
        json!({"ok":true,"action":"drain","requested_at":payload["requested_at"],"draining":drain_requested(home),"suppress_notification":suppress}),
    )
}

crate::native::inputs::fields! {
    Body {
        epoch,
        principal,
        requested_at,
        suppress_notification,
    }
    Params {
        suppress_notification => false,
    }
}

pub const MAX_PRINCIPAL_CHARS: usize = 128;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Descriptor {
        drain_reason,
    }
}

crate::native::inputs::required! {
    Params {
        principal,
    }
    Result {
        suppress_notification,
        was_draining,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Params {
        principal ["principal"],
    }
}

crate::native::inputs::assign! {
    Descriptor {
        set_drain_reason ["drain_reason"],
    }
}
