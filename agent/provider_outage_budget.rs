//! One durable automatic-recovery allowance per session and provider route.
//! Each transition runs inside the session owner's short write transaction.
//! No database lock survives a wait or a call to the provider.
use crate::persistence::{
    conversation::sessions::PROVIDER_OUTAGE_PREFIX, sqlite::conversation::sessions::Store,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

const WINDOW: f64 = 3600.;
const MARGIN: f64 = 1.;

#[derive(Default, Clone, PartialEq, Eq)]
pub struct Route {
    provider: String,
    endpoint: String,
    model: String,
}
impl Route {
    /// Only explicit, trusted transport settings determine the route.
    /// Do not persist a URL, which may contain credentials or query strings.
    pub fn new(provider: &str, base_url: &str, model: &str) -> Self {
        Self {
            provider: provider.into(),
            endpoint: base_url.into(),
            model: model.into(),
        }
    }
    fn digest(&self) -> String {
        let mut hash = Sha256::new();
        for part in [
            self.provider.as_bytes(),
            b"\0",
            self.endpoint.as_bytes(),
            b"\0",
            self.model.as_bytes(),
        ] {
            hash.update(part)
        }
        format!("{:x}", hash.finalize())
    }
    fn key(&self, sid: &str) -> String {
        format!("{PROVIDER_OUTAGE_PREFIX}{sid}:{}", &self.digest()[..16])
    }
    fn fields(&self) -> Value {
        if self.endpoint.is_empty() {
            json!({"provider":self.provider,"base_url":"","model":self.model})
        } else {
            json!({"provider":self.provider,"base_url_digest":format!("{:x}",Sha256::digest(self.endpoint.as_bytes())),"model":self.model})
        }
    }
}
fn clock() -> Result<f64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs_f64())
        .map_err(|_| "outage clock unavailable".into())
}

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
enum Reason {
    Expired,
    Exhausted,
    Stopped,
    Recovered,
}
impl Reason {
    fn name(self) -> &'static str {
        match self {
            Self::Expired => "expired",
            Self::Exhausted => "exhausted",
            Self::Stopped => "stopped",
            Self::Recovered => "recovered",
        }
    }
    fn gave_up(self) -> bool {
        matches!(self, Self::Expired | Self::Exhausted)
    }
}
#[derive(Debug, Clone)]
struct Record {
    start: f64,
    deadline: f64,
    total: u32,
    remaining: u32,
    last: Option<f64>,
    closed: Option<(Reason, f64)>,
}
impl Record {
    fn open(total: u32, now: f64) -> Self {
        Self {
            start: now,
            deadline: now + WINDOW,
            total,
            remaining: total,
            last: None,
            closed: None,
        }
    }
    fn encode(&self, sid: &str, route: &Route) -> String {
        json!({"v":1,"session_id":sid,"route":route.fields(),"first_outage_at":self.start,
            "deadline_at":self.deadline,"total_attempts":self.total,"remaining_attempts":self.remaining,
            "last_attempt_at":self.last,"closed_at":self.closed.map(|v|v.1),"closed_reason":self.closed.map(|v|v.0.name())}).to_string()
    }
    fn decode(raw: &str, sid: &str, route: &Route) -> Option<Self> {
        let data: Value = serde_json::from_str(raw).ok()?;
        if data["v"] != 1 || data["session_id"] != sid || data["route"] != route.fields() {
            return None;
        }
        let time = |k: &str| {
            data[k]
                .as_f64()
                .filter(|n| (0.0..=253402300799.).contains(n))
        };
        let count = |k: &str| u32::try_from(data[k].as_u64()?).ok();
        let start = time("first_outage_at")?;
        let deadline = time("deadline_at")?;
        let total = count("total_attempts")?;
        let remaining = count("remaining_attempts")?;
        if deadline < start || remaining > total {
            return None;
        }
        let last = if data["last_attempt_at"].is_null() {
            None
        } else {
            Some(time("last_attempt_at")?)
        };
        let closed = if data["closed_reason"].is_null() {
            None
        } else {
            let reason = match data["closed_reason"].as_str()? {
                "expired" => Reason::Expired,
                "exhausted" => Reason::Exhausted,
                "stopped" => Reason::Stopped,
                "recovered" => Reason::Recovered,
                _ => return None,
            };
            Some((reason, time("closed_at").unwrap_or(deadline)))
        };
        Some(Self {
            start,
            deadline,
            total,
            remaining,
            last,
            closed,
        })
    }
    fn stale(&self, now: f64) -> bool {
        now - self.last.unwrap_or(self.start) >= WINDOW
    }
    fn spent(&self, now: f64) -> Option<Reason> {
        if now >= self.deadline {
            Some(Reason::Expired)
        } else if self.remaining == 0 {
            Some(Reason::Exhausted)
        } else {
            None
        }
    }
    fn close(&mut self, reason: Reason, now: f64) {
        if self.closed.is_none()
            || reason == Reason::Recovered && self.closed.is_some_and(|(r, _)| r.gave_up())
        {
            self.closed = Some((reason, now))
        }
    }
    fn charge(&mut self, total: u32, now: f64) -> Result<Grant, Reason> {
        if let Some((reason, when)) = self.closed {
            if reason.gave_up() && now < when + WINDOW {
                return Err(reason);
            }
        }
        if self.closed.is_some() || self.stale(now) {
            *self = Self::open(total, now)
        }
        if let Some(reason) = self.spent(now) {
            self.close(reason, now);
            return Err(reason);
        }
        self.remaining -= 1;
        self.last = Some(now);
        Ok(Grant {
            start: self.start,
            deadline: self.deadline,
            attempt: self.total - self.remaining,
            total: self.total,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Grant {
    start: f64,
    deadline: f64,
    pub attempt: u32,
    pub total: u32,
}
impl Grant {
    pub fn capped_wait(self, delay: f64, now: f64) -> f64 {
        delay.min(self.deadline - now - MARGIN).max(0.)
    }
    fn valid(self, record: Option<&mut Record>, now: f64) -> bool {
        if let Some(current) = record.filter(|r| (r.start - self.start).abs() < 0.000001) {
            if let Some((reason, _)) = current.closed {
                return reason == Reason::Recovered;
            }
            if now >= current.deadline {
                current.close(Reason::Expired, now);
                return false;
            }
        }
        now < self.deadline
    }
}

pub(crate) struct Budget<'a> {
    db: &'a mut Store,
    route: Route,
}
impl<'a> Budget<'a> {
    pub fn new(db: &'a mut Store, route: Route) -> Self {
        Self { db, route }
    }
    fn update<T>(
        &mut self,
        apply: impl FnOnce(&mut Option<Record>, f64) -> T,
    ) -> Result<T, String> {
        let route = &self.route;
        let key = route.key(self.db.session_id());
        self.db.update_metadata(&key, |sid, raw| {
            let mut record = raw.and_then(|s| Record::decode(s, sid, route));
            let now = clock()?;
            let result = apply(&mut record, now);
            let encoded = record
                .map(|r| r.encode(sid, route))
                .filter(|s| Some(s.as_str()) != raw);
            Ok((result, encoded))
        })
    }
    pub fn charge(&mut self, total: u32) -> Result<Option<Grant>, String> {
        self.update(|slot, now| {
            slot.get_or_insert_with(|| Record::open(total, now))
                .charge(total, now)
                .ok()
        })
    }
    pub fn recheck(&mut self, grant: Grant) -> Result<bool, String> {
        self.update(|slot, now| grant.valid(slot.as_mut(), now))
    }
    pub fn wait(&self, grant: Grant, delay: f64) -> Result<f64, String> {
        Ok(grant.capped_wait(delay, clock()?))
    }
    pub fn close_spent(&mut self) -> Result<(), String> {
        self.update(|slot, now| {
            if let Some(record) = slot
                .as_mut()
                .filter(|r| r.closed.is_none() && !r.stale(now))
            {
                if let Some(reason) = record.spent(now) {
                    record.close(reason, now)
                }
            }
        })
    }
    pub fn finish(&mut self, stopped: bool) -> Result<(), String> {
        if !self
            .db
            .has_metadata(&self.route.key(self.db.session_id()))?
        {
            return Ok(());
        }
        self.update(|slot, now| {
            if let Some(record) = slot.as_mut() {
                record.close(
                    if stopped {
                        Reason::Stopped
                    } else {
                        Reason::Recovered
                    },
                    now,
                )
            }
        })
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct OutageRoute {
        session_id: String,
        provider: String,
        base_url: String,
        model: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct OutageRecord {
        first_outage_at: f64,
        deadline_at: f64,
        total_attempts: i64,
        remaining_attempts: i64,
        last_attempt_at: Option<f64> => null,
        closed_at: Option<f64> => null,
        closed_reason: Option<String> => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        closed_at,
        closed_reason,
        last_attempt_at,
        route,
        session_id,
        v,
    }
    State {
        current_turn_id ["_current_turn_id"],
    }
}

pub const OUTAGE_DEADLINE_S: f64 = 3600.0;
pub const DEADLINE_MARGIN_S: f64 = 1.0;

crate::native::inputs::required! {
    Data {
        closed_at,
        deadline_at,
        first_outage_at,
        last_attempt_at,
        remaining_attempts,
        total_attempts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn charges_retain_original_allowance() {
        let mut r = Record::open(2, 100.);
        assert_eq!(r.charge(9, 100.).unwrap().attempt, 1);
        let grant = r.charge(1, 120.).unwrap();
        assert_eq!((grant.attempt, grant.total), (2, 2));
        assert_eq!(r.charge(7, 130.).unwrap_err(), Reason::Exhausted);
        assert_eq!(r.charge(7, 3729.).unwrap_err(), Reason::Exhausted);
        assert_eq!(r.charge(7, 3730.).unwrap().attempt, 1);
        assert_eq!(r.remaining, 6);
    }
    #[test]
    fn stale_and_active_deadlines_differ() {
        let mut open = Record::open(4, 100.);
        open.charge(4, 150.).unwrap();
        let mut stale = open.clone();
        assert_eq!(open.charge(4, 3700.).unwrap_err(), Reason::Expired);
        let new = stale.charge(3, 3750.).unwrap();
        assert_eq!(new.attempt, 1);
        assert_eq!(new.deadline, 7350.);
    }
    #[test]
    fn wait_capped_and_rechecked_after_suspend() {
        let mut r = Record::open(3, 0.);
        let g = r.charge(3, 1.).unwrap();
        assert_eq!(g.capped_wait(30., 3590.), 9.);
        assert_eq!(g.capped_wait(30., 3599.), 0.);
        assert!(!g.valid(None, 3601.));
        assert!(!g.valid(Some(&mut r), 3600.));
        assert_eq!(r.closed, Some((Reason::Expired, 3600.)));
        r.close(Reason::Recovered, 3601.);
        assert!(g.valid(Some(&mut r), 3602.));
        assert_eq!(r.charge(2, 3603.).unwrap().total, 2)
    }
    #[test]
    fn concurrent_stop_blocks_waiter() {
        let mut r = Record::open(3, 0.);
        let g = r.charge(3, 1.).unwrap();
        r.close(Reason::Stopped, 3.);
        r.close(Reason::Recovered, 4.);
        assert!(!g.valid(Some(&mut r), 4.));
        assert_eq!(r.charge(3, 5.).unwrap().attempt, 1)
    }
    #[test]
    fn replacement_does_not_inherit_previous_deadline() {
        let mut r = Record::open(2, 0.);
        let g = r.charge(2, 1.).unwrap();
        let mut next = Record::open(2, 20.);
        assert!(!g.valid(Some(&mut next), 3600.));
        assert_eq!(next.closed, None)
    }
    #[test]
    fn route_keys_and_record_validation() {
        let route = Route::new("local", "https://example.invalid/?key=private", "m");
        let other = Route::new("local", "other", "m");
        let r = Record::open(3, 50.);
        let text = r.encode("s", &route);
        assert!(!text.contains("private"));
        assert_ne!(route.key("s"), route.key("t"));
        assert_ne!(route.key("s"), other.key("s"));
        assert!(Record::decode(&text, "s", &route).is_some());
        assert!(Record::decode(&text, "s", &other).is_none());
        assert!(Record::decode(&text, "t", &route).is_none());
        for bad in ["null", "{}", "{"] {
            assert!(Record::decode(bad, "s", &route).is_none())
        }
        for (key, bad) in [
            ("v", json!(2)),
            ("remaining_attempts", json!(4)),
            ("deadline_at", json!(0)),
            ("last_attempt_at", json!("bad")),
        ] {
            let mut v: Value = serde_json::from_str(&text).unwrap();
            v[key] = bad;
            assert!(Record::decode(&v.to_string(), "s", &route).is_none())
        }
    }
}
