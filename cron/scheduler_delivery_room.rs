//! Local Group Chat routing. All persistence handles are supplied by the host.
use serde_json::{json, Value};
pub const ROOM_PLATFORM: &str = "room";
fn address_parts(address: &str) -> Option<(&str, Option<&str>)> {
    let (room, profile) = address
        .split_once('@')
        .map_or((address, None), |(a, b)| (a, Some(b)));
    if !room
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || !room
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return None;
    }
    if profile.is_some_and(|s| {
        s.is_empty()
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    }) {
        return None;
    }
    Some((room, profile))
}
/// None indicates another platform, Some("") is a malformed room address.
pub fn parse_room_deliver_token(part: &str) -> Option<&str> {
    let (prefix, address) = part.trim().split_once(':')?;
    if !prefix.eq_ignore_ascii_case(ROOM_PLATFORM) {
        return None;
    }
    let address = address.trim();
    Some(if address_parts(address).is_some() {
        address
    } else {
        ""
    })
}
pub fn resolve_room_target(address: &str) -> Option<Value> {
    address_parts(address)?;
    Some(json!({"platform":ROOM_PLATFORM,"chat_id":address,"thread_id":null}))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomStore<'a> {
    Profile(Option<&'a str>),
    Shared,
    RootProfile,
}
#[derive(Debug)]
pub enum RoomError {
    AuthorityConflict(String),
    Other(String),
}
pub struct RoomPost<'a> {
    pub room_id: &'a str,
    pub job_id: &'a str,
    pub job_name: String,
    pub run_key: &'a str,
    pub text: String,
    pub notice: bool,
}
pub trait RoomDelivery {
    fn profile_exists(&self, name: &str) -> bool;
    fn hosted(&self, store: RoomStore<'_>, room: &str) -> Result<bool, RoomError>;
    fn native_owner(&self, store: RoomStore<'_>, room: &str) -> Result<bool, RoomError>;
    fn handed_off(&self, room: &str) -> Result<bool, RoomError>;
    fn new_run_key(&self) -> String;
    fn redact(&self, text: &str) -> Result<String, RoomError>;
    fn post(&self, store: RoomStore<'_>, post: RoomPost<'_>) -> Result<(), RoomError>;
}
fn find_room_store<'a>(
    host: &dyn RoomDelivery,
    room: &str,
    profile: Option<&'a str>,
) -> Result<Option<RoomStore<'a>>, RoomError> {
    let local = RoomStore::Profile(profile);
    if host.hosted(local, room)? && host.native_owner(local, room)? {
        return Ok(Some(local));
    }
    if !host.hosted(RoomStore::Shared, room)? {
        return Ok(None);
    }
    let root = RoomStore::RootProfile;
    if host.handed_off(room)? && host.hosted(root, room)? && host.native_owner(root, room)? {
        return Ok(Some(root));
    }
    Ok(Some(RoomStore::Shared))
}
pub fn deliver_to_room(
    host: &dyn RoomDelivery,
    job: &mut Value,
    content: &str,
    address: &str,
    for_failure: bool,
) -> Result<(), String> {
    let target = format!("room:{address}");
    let (room, profile) = address_parts(address)
        .ok_or_else(|| format!("{target}: malformed room delivery target"))?;
    if let Some(name) = profile {
        if !host.profile_exists(name) {
            return Err(format!("{target}: no profile named '{name}' on this machine (Room settings shows the exact target)"));
        }
    }
    let error = |err| match err {
        RoomError::Other(msg) => format!("{target} delivery failed: {msg}"),
        RoomError::AuthorityConflict(msg) => {
            let lead = profile
                .map(|s| format!("@{s} does not host it. "))
                .unwrap_or_default();
            format!("{target} delivery failed: {msg} {lead}If a profile's gateway hosts this room, deliver to room:{room}@<that profile> (Room settings shows the exact target).")
        }
    };
    let store = find_room_store(host, room, profile)
        .map_err(error)?
        .ok_or_else(|| format!("{target}: no live Group Chat with that id on this machine"))?;
    if !job.is_object() {
        return Err("invalid job".into());
    }
    if ["execution_id", "_room_run_key"]
        .iter()
        .all(|k| job[*k].as_str().is_none_or(str::is_empty))
    {
        job["_room_run_key"] = json!(host.new_run_key())
    }
    let key = job["execution_id"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| job["_room_run_key"].as_str().filter(|v| !v.is_empty()))
        .ok_or("missing room run key")?;
    let id = job["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("job");
    let name = job["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(id);
    host.post(
        store,
        RoomPost {
            room_id: room,
            job_id: id,
            job_name: host.redact(name).map_err(error)?,
            run_key: key,
            text: host.redact(content).map_err(error)?,
            notice: for_failure,
        },
    )
    .map_err(error)
}
crate::native::patterns::compiled!(
    ROOM_TOKEN_PATTERN,
    r#"\A(?:^(?P<room>[A-Za-z0-9][A-Za-z0-9._:-]*)(?:@(?P<profile>[A-Za-z0-9_-]+))?$)\z"#
);

crate::native::inputs::fields! {
    Event {
        idempotent,
        seq,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Job {
        execution_id,
        id || "job",
        name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens_do_not_fall_back_on_bad_profile() {
        assert_eq!(
            parse_room_deliver_token(" Room: team.a:1@dev_2 "),
            Some("team.a:1@dev_2")
        );
        assert_eq!(parse_room_deliver_token("room:x@../y"), Some(""));
        assert_eq!(parse_room_deliver_token("slack:x"), None);
    }
}
