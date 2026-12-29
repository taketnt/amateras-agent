//! Decision logic for local Windows pipes. OS-side evidence is supplied by the native host.
pub use super::control_socket::windows_pipe_name;
use super::control_socket::{MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES};
use std::time::Instant;
pub const GATEWAY_ELEVATED: &str = "gateway_elevated";
pub const GATEWAY_OTHER_SESSION: &str = "gateway_other_session";
pub const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedOwner {
    pub reason_code: &'static str,
    pub pid: u32,
    pub remedy: String,
}
pub fn classify_refused_owner(
    own_session: Option<u32>,
    owner_session: Option<u32>,
    own_elevated: bool,
    owner_elevated: Option<bool>,
) -> Option<&'static str> {
    if matches!((own_session,owner_session),(Some(a),Some(b)) if a!=b) {
        return Some(GATEWAY_OTHER_SESSION);
    }
    if !own_elevated
        && (owner_elevated == Some(true) || owner_elevated.is_none() && owner_session.is_some())
    {
        return Some(GATEWAY_ELEVATED);
    }
    None
}
pub fn refused_owner_remedy(reason: &str, pid: u32) -> String {
    match reason {
        GATEWAY_ELEVATED => format!("Restart gateway PID {pid} without elevation."),
        GATEWAY_OTHER_SESSION => format!(
            "Gateway PID {pid} belongs to another logon session. Use one gateway per profile."
        ),
        _ => "Unable to verify the local pipe owner.".into(),
    }
}
pub struct PipeSecurity<'a> {
    pub owner: &'a str,
    pub allow_entries: &'a [(u8, String)],
}
pub struct ServerEvidence<'a> {
    pub pid: u32,
    pub own_sid: &'a str,
    pub process_sid: Option<&'a str>,
    pub security: Option<PipeSecurity<'a>>,
    pub own_session: Option<u32>,
    pub server_session: Option<u32>,
    pub own_elevated: bool,
    pub server_elevated: Option<bool>,
}
fn valid_sid(s: &str) -> bool {
    let mut fields = s.split('-');
    fields.next() == Some("S")
        && fields.next() == Some("1")
        && fields.clone().count() >= 2
        && fields.all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
pub fn judge_pipe_server(e: &ServerEvidence<'_>) -> Result<String, RefusedOwner> {
    let fail = |reason: &'static str| RefusedOwner {
        reason_code: reason,
        pid: e.pid,
        remedy: refused_owner_remedy(reason, e.pid),
    };
    if e.pid == 0 || !valid_sid(e.own_sid) || e.process_sid.is_some_and(|sid| sid != e.own_sid) {
        return Err(fail("peer_mismatch"));
    }
    let admin = e
        .security
        .as_ref()
        .is_some_and(|s| s.owner == ADMINISTRATORS_SID);
    if e.process_sid.is_none() {
        let security = e.security.as_ref().ok_or_else(|| fail("peer_unverified"))?;
        if (security.owner != e.own_sid && !admin)
            || !matches!(security.allow_entries,[(0,sid)] if sid==e.own_sid)
        {
            return Err(fail("peer_mismatch"));
        }
    }
    let elevated = e.server_elevated.or(admin.then_some(true));
    if let Some(reason) =
        classify_refused_owner(e.own_session, e.server_session, e.own_elevated, elevated)
    {
        return Err(fail(reason));
    }
    if e.process_sid.is_none() || (!e.own_elevated && elevated.is_none()) {
        return Err(fail("peer_unverified"));
    }
    Ok(format!("sid:{}", e.own_sid))
}
pub fn remaining_ms(deadline: Instant) -> u32 {
    deadline
        .saturating_duration_since(Instant::now())
        .as_millis()
        .min(u128::from(u32::MAX - 1)) as u32
}
/// Accumulate one bounded JSON line; reject trailing requests and timed-out reads.
pub fn read_line(
    chunks: impl IntoIterator<Item = Vec<u8>>,
    deadline: Instant,
    request: bool,
) -> Result<Vec<u8>, &'static str> {
    let limit = if request {
        MAX_REQUEST_BYTES
    } else {
        MAX_RESPONSE_BYTES + 1
    };
    let mut line = Vec::new();
    for chunk in chunks {
        if Instant::now() >= deadline || chunk.is_empty() || chunk.len() > limit - line.len() {
            return Err("invalid control frame");
        }
        if let Some(pos) = chunk.iter().position(|b| *b == b'\n') {
            if pos + 1 != chunk.len() {
                return Err("trailing control data");
            }
            line.extend(chunk);
            return Ok(line);
        }
        line.extend(chunk)
    }
    Err("incomplete control frame")
}
