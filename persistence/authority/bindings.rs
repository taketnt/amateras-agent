//! Local and routed session identities, validated creation receipts, and the
//! backend contract that reserves them together with their routes.
use super::admissions::AdmissionGate;
use super::vocabulary::{OwnerRule, CRON_REQUEST_PREFIX};
use crate::persistence::core::{
    errors::PersistenceError,
    fences::AuthorityEpoch,
    identity::{JsonValue, SessionId},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

pub type Object = serde_json::Map<String, JsonValue>;
pub type BindingResult<T> = Result<T, PersistenceError>;

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

pub fn local_session_id(profile_id: &str, principal_id: &str, request_id: &str) -> SessionId {
    // json.dumps defaults to ensure_ascii here, unlike admission fingerprints.
    let compact =
        serde_json::to_string(&[profile_id, principal_id, request_id]).expect("UTF-8 strings");
    let mut ascii = String::new();
    for unit in compact.encode_utf16() {
        if unit < 127 {
            ascii.push(unit as u8 as char);
        } else {
            write!(ascii, "\\u{unit:04x}").unwrap();
        }
    }
    SessionId(format!("local-{}", digest(&ascii)))
}

pub fn cron_request_id(job_id: &str, execution_id: &str) -> String {
    format!("{CRON_REQUEST_PREFIX}{job_id}:{execution_id}")
}

pub fn cron_run_from_request<'a>(
    request_id: &'a str,
    job_id: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let rest = request_id.strip_prefix(CRON_REQUEST_PREFIX)?;
    let (job, run) = match job_id {
        Some(job) => (
            rest.get(..job.len())?,
            rest.strip_prefix(job)?.strip_prefix(':')?,
        ),
        None => {
            let (job, run) = rest.split_once(':')?;
            if run.contains(':') {
                return None;
            }
            (job, run)
        }
    };
    (!job.is_empty() && !run.is_empty()).then_some((job, run))
}

pub fn legacy_cron_run_job(session_id: &str) -> Option<&str> {
    let rest = session_id
        .strip_suffix('\n')
        .unwrap_or(session_id)
        .strip_prefix("cron_")?;
    let (prefix, time) = rest.rsplit_once('_')?;
    let (job, date) = prefix.rsplit_once('_')?;
    (!job.is_empty()
        && !job.contains('\n')
        && date.len() == 8
        && time.len() == 6
        && date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit()))
    .then_some(job)
}

pub fn api_generation_id(session_id: &str, generation: i64) -> SessionId {
    if generation == 0 {
        return session_id.into();
    }
    SessionId(format!(
        "api-{}",
        &digest(&format!("{session_id}\0{generation}"))[..16]
    ))
}

pub fn room_session_id(identity: [&str; 4], generation: i64) -> SessionId {
    let mut seed = identity.join("\0");
    if generation != 0 {
        write!(seed, "\0{generation}").unwrap();
    }
    SessionId(format!("room_{}", &digest(&seed)[..32]))
}

pub fn generation_request_id(base_request_id: &str, generation: i64) -> String {
    if generation == 0 {
        base_request_id.into()
    } else {
        format!("{base_request_id}:{generation}")
    }
}

fn digits(s: &str) -> Option<u32> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())
        .flatten()
}

fn valid_date(date: &str) -> Option<()> {
    if !date.is_ascii() || date.len() < 7 {
        return None;
    }
    let year = digits(&date[..4])?;
    if year == 0 {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let extended = date.as_bytes()[4] == b'-';
    let rest = &date[if extended { 5 } else { 4 }..];
    if let Some(week) = rest.strip_prefix('W') {
        let n = digits(week.get(..2)?)?;
        let tail = &week[2..];
        if !tail.is_empty() {
            let day = if extended {
                tail.strip_prefix('-')?
            } else {
                tail
            };
            if day.len() != 1 || !(1..=7).contains(&digits(day)?) {
                return None;
            }
        }
        let y = year - 1;
        let jan1 = (y + y / 4 - y / 100 + y / 400) % 7;
        return ((1..=52).contains(&n) || n == 53 && (jan1 == 3 || jan1 == 2 && leap))
            .then_some(());
    }
    let month = digits(rest.get(..2)?)?;
    let day = if extended {
        rest[2..].strip_prefix('-')?
    } else {
        &rest[2..]
    };
    let limit = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    (day.len() == 2 && (1..=limit).contains(&digits(day)?)).then_some(())
}

fn valid_clock(clock: &str) -> Option<()> {
    let clock = if let Some((t, f)) = clock.split_once(['.', ',']) {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        t
    } else {
        clock
    };
    if !clock.is_ascii() || clock.len() < 2 || digits(&clock[..2])? > 23 {
        return None;
    }
    let extended = clock[2..].starts_with(':');
    let mut rest = &clock[2..];
    for _ in 0..2 {
        if rest.is_empty() {
            return Some(());
        }
        if extended {
            rest = rest.strip_prefix(':')?;
        }
        if digits(rest.get(..2)?)? > 59 {
            return None;
        }
        rest = &rest[2..];
    }
    rest.is_empty().then_some(())
}

fn valid_iso(s: &str) -> bool {
    for length in [10, 8, 7] {
        let Some(date) = s.get(..length) else {
            continue;
        };
        if valid_date(date).is_none() {
            continue;
        }
        if s.len() == length {
            return true;
        }
        let clock = &s[length..];
        let Some(separator) = clock.chars().next() else {
            continue;
        };
        let clock = &clock[separator.len_utf8()..];
        if let Some((time, offset)) = clock.split_once(['+', '-']) {
            if valid_clock(time).is_some() && valid_clock(offset).is_some() {
                return true;
            }
        } else if valid_clock(clock.strip_suffix('Z').unwrap_or(clock)).is_some() {
            return true;
        }
    }
    false
}

fn validate_entry(record: &str, entry: &Object, id: &SessionId) -> Result<(), String> {
    if entry.get("session_id").and_then(JsonValue::as_str) != Some(id.0.as_str()) {
        return Err(format!(
            "{record}.entry['session_id'] must equal session_id"
        ));
    }
    for name in ["created_at", "updated_at"] {
        let text = entry
            .get(name)
            .and_then(JsonValue::as_str)
            .ok_or_else(|| format!("{record}.entry['{name}'] must be an ISO-8601 string"))?;
        if !valid_iso(text) {
            return Err(format!(
                "{record}.entry['{name}'] is not ISO-8601: {text:?}"
            ));
        }
    }
    Ok(())
}

fn require_text(record: &str, fields: &[(&str, &str)]) -> Result<(), String> {
    for (name, value) in fields {
        if value.is_empty() {
            return Err(format!("{record}.{name} must be a non-empty string"));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionBindingInput {
    pub profile_id: String,
    pub principal_id: String,
    pub request_id: String,
    pub session_id: SessionId,
    pub route: String,
    pub entry: Object,
    pub policy: Object,
    pub created_source: Option<String>,
    pub legacy_session_id: Option<String>,
    pub lineage: Option<Vec<SessionId>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSessionBinding(SessionBindingInput);

impl std::ops::Deref for NewSessionBinding {
    type Target = SessionBindingInput;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

fn truthy(value: &JsonValue) -> bool {
    match value {
        JsonValue::Null => false,
        JsonValue::Bool(b) => *b,
        JsonValue::Number(n) => n.as_f64() != Some(0.0),
        JsonValue::String(s) => !s.is_empty(),
        JsonValue::Array(a) => !a.is_empty(),
        JsonValue::Object(o) => !o.is_empty(),
    }
}

impl NewSessionBinding {
    pub fn new(input: SessionBindingInput) -> Result<Self, String> {
        require_text(
            "NewSessionBinding",
            &[
                ("profile_id", &input.profile_id),
                ("principal_id", &input.principal_id),
                ("request_id", &input.request_id),
                ("session_id", &input.session_id.0),
                ("route", &input.route),
            ],
        )?;
        if input.legacy_session_id.as_deref() == Some("") {
            return Err(
                "NewSessionBinding.legacy_session_id must be a non-empty string or None".into(),
            );
        }
        if input
            .policy
            .get("source")
            .and_then(JsonValue::as_str)
            .is_none_or(str::is_empty)
        {
            return Err("NewSessionBinding.policy['source'] must be a non-empty string".into());
        }
        if !input
            .policy
            .get("request_json")
            .is_some_and(JsonValue::is_string)
        {
            return Err("NewSessionBinding.policy['request_json'] must be a string (the replay dedup digest)".into());
        }
        for key in ["model", "cwd"] {
            match input.policy.get(key) {
                None => {
                    return Err(format!(
                        "NewSessionBinding.policy must carry '{key}' (a string or None)"
                    ))
                }
                Some(JsonValue::Null | JsonValue::String(_)) => (),
                _ => {
                    return Err(format!(
                        "NewSessionBinding.policy['{key}'] must be a string or None"
                    ))
                }
            }
        }
        validate_entry("NewSessionBinding", &input.entry, &input.session_id)?;
        if !input
            .entry
            .get("origin")
            .and_then(|v| v.get("chat_id"))
            .is_some_and(truthy)
        {
            return Err(
                "NewSessionBinding.entry['origin'] must be a mapping with a non-empty 'chat_id'"
                    .into(),
            );
        }
        if input.lineage.as_ref().is_some_and(Vec::is_empty) {
            return Err("NewSessionBinding.lineage must be non-empty when set".into());
        }
        Ok(Self(input))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionBinding {
    pub profile_id: String,
    pub principal_id: String,
    pub request_id: String,
    pub session_id: SessionId,
    pub route: String,
    pub entry: Object,
    pub policy: Object,
    pub lineage: Vec<SessionId>,
    pub legacy_session_id: Option<String>,
}

impl SessionBinding {
    pub fn current_target(&self) -> SessionId {
        match self.entry.get("session_id") {
            Some(JsonValue::String(s)) => SessionId(s.clone()),
            None | Some(JsonValue::Null) => SessionId("None".into()),
            Some(other) => SessionId(other.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReservedBinding {
    pub binding: SessionBinding,
    pub created: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LocalLineage {
    pub owner: SessionId,
    pub lineage: Vec<SessionId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BindingMarks {
    pub policy: bool,
    pub legacy: bool,
    pub lineage_owner: Option<SessionId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LegacyAdoptionScan {
    pub session_ids: Vec<SessionId>,
    pub marked: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiBindingInput {
    pub session_id: SessionId,
    pub route: String,
    pub storage_source: String,
    pub title: Option<String>,
    pub declared_key: Option<String>,
    pub caller_key: Option<String>,
    pub origin: Object,
    pub entry: Object,
    pub receipt: Object,
    pub started_at: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewApiBinding(ApiBindingInput);
impl std::ops::Deref for NewApiBinding {
    type Target = ApiBindingInput;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl NewApiBinding {
    pub fn new(input: ApiBindingInput) -> Result<Self, String> {
        require_text(
            "NewApiBinding",
            &[
                ("session_id", &input.session_id.0),
                ("route", &input.route),
                ("storage_source", &input.storage_source),
            ],
        )?;
        for (name, v) in [
            ("title", &input.title),
            ("declared_key", &input.declared_key),
            ("caller_key", &input.caller_key),
        ] {
            if v.as_deref() == Some("") {
                return Err(format!(
                    "NewApiBinding.{name} must be a non-empty string or None"
                ));
            }
        }
        if !input
            .origin
            .get("user_id")
            .is_some_and(JsonValue::is_string)
        {
            return Err("NewApiBinding.origin['user_id'] must be a string".into());
        }
        validate_entry("NewApiBinding", &input.entry, &input.session_id)?;
        if input.receipt.get("session_id").and_then(JsonValue::as_str)
            != Some(input.session_id.0.as_str())
        {
            return Err("NewApiBinding.receipt['session_id'] must equal session_id".into());
        }
        Ok(Self(input))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiBinding {
    pub profile_id: String,
    pub session_id: SessionId,
    pub route: String,
    pub entry: Object,
    pub declared_key: Option<String>,
    pub storage_source: String,
    pub room_identity: Option<[String; 4]>,
    pub room_generation: i64,
}

impl ApiBinding {
    pub fn new(profile_id: String, session_id: SessionId, route: String, entry: Object) -> Self {
        Self {
            profile_id,
            session_id,
            route,
            entry,
            declared_key: None,
            storage_source: "api_server".into(),
            room_identity: None,
            room_generation: 0,
        }
    }
}

/// Each mutating operation checks the epoch and commits atomically. Admission
/// gates run inside the write after the epoch check, including on retries.
pub trait SessionBindingRepository: Send + Sync {
    fn reserve(
        &self,
        epoch: AuthorityEpoch,
        binding: &NewSessionBinding,
        client_request: Option<&Object>,
        owner: Option<&OwnerRule>,
    ) -> BindingResult<ReservedBinding>;
    fn adopt_untracked_compression(
        &self,
        epoch: AuthorityEpoch,
        session_id: &SessionId,
        expected: &SessionBinding,
    ) -> BindingResult<()>;
    fn reset_target(
        &self,
        epoch: AuthorityEpoch,
        parent_session_id: &SessionId,
        entry: &Object,
    ) -> BindingResult<()>;
    fn end_idle(
        &self,
        epoch: AuthorityEpoch,
        session_id: &SessionId,
        target_id: &SessionId,
        reason: &str,
    ) -> BindingResult<usize>;
    fn bind_api(
        &self,
        epoch: AuthorityEpoch,
        binding: &NewApiBinding,
        gate: AdmissionGate<'_>,
        walked_from: Option<&SessionId>,
    ) -> BindingResult<()>;
    fn release_handed_off_receipts(
        &self,
        epoch: AuthorityEpoch,
        lanes: &HashSet<String>,
    ) -> BindingResult<HashMap<String, (String, String)>>;
    fn target_has_history(&self, session_id: &str) -> BindingResult<bool>;
    fn receipt(&self, session_id: &SessionId) -> BindingResult<SessionBinding>;
    fn local_session_ids(&self) -> BindingResult<Vec<SessionId>>;
    fn acp_session_ids(&self) -> BindingResult<Vec<SessionId>>;
    fn list_lineages(&self) -> BindingResult<Vec<LocalLineage>>;
    fn binding_marks(
        &self,
        session_id: &SessionId,
        lineage_of: Option<&SessionId>,
    ) -> BindingResult<BindingMarks>;
    fn lineage_owner(&self, session_id: &SessionId) -> BindingResult<SessionId>;
    fn conversation_ids(&self, session_id: &SessionId) -> BindingResult<Vec<SessionId>>;
    fn validate_lineage(&self, receipt: &SessionBinding) -> BindingResult<SessionId>;
    fn compression_adoptable(&self, receipt: &SessionBinding) -> BindingResult<bool>;
    fn restorable(&self, receipt: &SessionBinding) -> BindingResult<SessionBinding>;
    fn authorize_history(
        &self,
        session_id: &SessionId,
        profile_id: &str,
        subject: &str,
        may_create: bool,
        native_transport: Option<bool>,
        owner: Option<&OwnerRule>,
    ) -> BindingResult<bool>;
    fn api_binding(&self, session_id: &SessionId) -> BindingResult<Option<ApiBinding>>;
    fn declared_session(&self, declared_key: &str) -> BindingResult<Option<SessionId>>;
    fn legacy_adoption_scan(&self, owner: &OwnerRule) -> BindingResult<LegacyAdoptionScan>;
    fn history_binding(&self, session_id: &SessionId) -> BindingResult<Option<String>>;
    fn history_bindings(
        &self,
        session_ids: &[SessionId],
    ) -> BindingResult<HashMap<SessionId, Option<String>>>;
    fn handoff_head(&self, session_id: &SessionId)
        -> BindingResult<(Option<SessionId>, SessionId)>;
    fn boot_session_ids(&self) -> BindingResult<Vec<SessionId>>;
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SessionBinding {
        profile_id,
        principal_id,
        request_id,
        session_id [one SessionId],
        route,
        entry,
        policy,
        lineage [many SessionId],
        legacy_session_id => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LocalLineage {
        owner [one SessionId],
        lineage [many SessionId],
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BindingMarks {
        policy,
        legacy,
        lineage_owner [optional SessionId] => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LegacyAdoptionScan {
        session_ids [many SessionId],
        marked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn object(value: JsonValue) -> Object {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn generation_digests_match_local_api_and_room_formats() {
        assert_eq!(
            local_session_id("日本", "😀", "\x7f").0,
            "local-4ae0a3754acc2a53dd5d268e3da8cdb1963a8b5e7a2faa51f84bca07f1117123"
        );
        assert_eq!(api_generation_id("abc", 0).0, "abc");
        assert_eq!(api_generation_id("abc", 1).0, "api-073d6fbfb1d426b3");
        let room = ["home", "room", "user", "profile"];
        assert_eq!(
            room_session_id(room, 0).0,
            "room_222e7fadfb4ab9b18d6d6360672547d9"
        );
        assert_eq!(
            room_session_id(room, 1).0,
            "room_6f0bdd315533de0b67f11dbaa8089247"
        );
        assert_eq!(generation_request_id("x", 0), "x");
        assert_eq!(generation_request_id("x", 3), "x:3");
    }

    #[test]
    fn cron_disambiguates_ids_by_supplied_job() {
        let id = cron_request_id("a:b", "c:d");
        assert_eq!(cron_run_from_request(&id, None), None);
        assert_eq!(
            cron_run_from_request(&id, Some("a:b")),
            Some(("a:b", "c:d"))
        );
        assert_eq!(cron_run_from_request("cron:x:y", None), Some(("x", "y")));
        assert_eq!(cron_run_from_request("cron::x", None), None);
        assert_eq!(legacy_cron_run_job("cron_x_y_20251231_235959"), Some("x_y"));
        assert_eq!(legacy_cron_run_job("cron_x_20251231_12345x"), None);
    }

    #[test]
    fn checks_calendar_and_offset_bounds() {
        for good in [
            "2024-02-29",
            "20260101T150033+0900",
            "2025-11-07 01:02:03.1Z",
            "2025-W02-1T23:59:59-05:00",
        ] {
            assert!(valid_iso(good), "{good}");
        }
        for bad in [
            "",
            "2025-02-29",
            "0000-02-29",
            "2026-11-31",
            "2026-10-10T24:00",
            "2026-10-10T23:00+24:00",
            "2025-11-07T",
            "日時不正",
        ] {
            assert!(!valid_iso(bad), "{bad}");
        }
    }

    fn entry() -> Object {
        object(
            json!({"session_id":"s","created_at":"2024-02-29","updated_at":"2026-10-10T23:00+09:00","origin":{"chat_id":"c"}}),
        )
    }

    #[test]
    fn local_reservation_requires_policy_keys_and_self_target() {
        let mut input = SessionBindingInput {
            profile_id: "p".into(),
            principal_id: "u".into(),
            request_id: "r".into(),
            session_id: "s".into(),
            route: "route".into(),
            entry: entry(),
            policy: object(json!({"source":"cli","model":null,"cwd":null,"request_json":"{}"})),
            created_source: None,
            legacy_session_id: None,
            lineage: None,
        };
        assert!(NewSessionBinding::new(input.clone()).is_ok());
        input.lineage = Some(Vec::new());
        assert!(NewSessionBinding::new(input.clone()).is_err());
        input.lineage = None;
        input.entry.insert("session_id".into(), json!("other"));
        assert!(NewSessionBinding::new(input.clone()).is_err());
        input.entry = entry();
        input.policy.remove("cwd");
        assert!(NewSessionBinding::new(input).is_err());
    }

    #[test]
    fn api_creation_checks_route_and_receipt_against_identity() {
        let mut input = ApiBindingInput {
            session_id: "s".into(),
            route: "route".into(),
            storage_source: "api_server".into(),
            title: None,
            declared_key: None,
            caller_key: None,
            origin: object(json!({"user_id":"u"})),
            entry: entry(),
            receipt: object(json!({"session_id":"s"})),
            started_at: 1.0,
        };
        assert!(NewApiBinding::new(input.clone()).is_ok());
        input.title = Some(String::new());
        assert!(NewApiBinding::new(input.clone()).is_err());
        input.title = None;
        input.receipt.insert("session_id".into(), json!("wrong"));
        assert!(NewApiBinding::new(input).is_err());
    }
}
