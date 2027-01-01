//! Durable recurring instructions. Claiming returns text and never starts inference.
use crate::persistence::housekeeping::state_meta::{MetaKey, StateMetaRepository};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const MIN_INTERVAL_SECONDS: i64 = 60;
pub const POLL_SECONDS: f64 = 5.;
const PREFIX: &str = "heartbeat:";

pub fn interval_seconds(text: &str) -> Option<i64> {
    let lowered = text.trim().to_ascii_lowercase();
    let s = lowered
        .strip_prefix("every")
        .filter(|s| s.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .unwrap_or(&lowered);
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit() && c != '.')?);
    if num.starts_with('.') || num.ends_with('.') {
        return None;
    }
    let factor = match unit.trim() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1.,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600.,
        "d" | "day" | "days" => 86400.,
        _ => return None,
    };
    let n = num.parse::<f64>().ok()? * factor;
    (n.is_finite() && n < i64::MAX as f64).then_some(n as i64)
}

pub fn parse_interval(text: &str) -> Option<i64> {
    interval_seconds(text).map(|s| if s < MIN_INTERVAL_SECONDS { -1 } else { s })
}

pub fn format_interval(seconds: i64) -> String {
    for (n, s) in [(86400, "d"), (3600, "h"), (60, "m")] {
        if seconds % n == 0 {
            return format!("{}{s}", seconds / n);
        }
    }
    format!("{seconds}s")
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeartbeatState {
    pub prompt: String,
    pub interval_seconds: i64,
    pub status: String,
    pub created_at: f64,
    pub last_fired_at: f64,
    pub fire_count: u64,
}

impl HeartbeatState {
    pub fn to_json(&self) -> String {
        json!({"prompt":self.prompt,"interval_seconds":self.interval_seconds,"status":self.status,
            "created_at":self.created_at,"last_fired_at":self.last_fired_at,"fire_count":self.fire_count}).to_string()
    }

    pub fn from_json(raw: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(raw).ok()?;
        v.as_object()?;
        let number = |k: &str| {
            if v[k].is_null() {
                Some(0.)
            } else {
                v[k].as_f64()
                    .or_else(|| v[k].as_str()?.parse().ok())
                    .filter(|n| n.is_finite())
            }
        };
        Some(Self {
            prompt: v["prompt"].as_str().unwrap_or_default().into(),
            interval_seconds: number("interval_seconds")? as i64,
            status: v["status"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("active")
                .into(),
            created_at: number("created_at")?,
            last_fired_at: number("last_fired_at")?,
            fire_count: v["fire_count"]
                .as_u64()
                .unwrap_or(number("fire_count")? as u64),
        })
    }

    fn due_at(&self) -> f64 {
        let anchor = if self.last_fired_at != 0. {
            self.last_fired_at
        } else {
            self.created_at
        };
        anchor + self.interval_seconds as f64
    }

    pub fn is_due(&self, now: f64) -> bool {
        self.status == "active"
            && !self.prompt.is_empty()
            && self.interval_seconds > 0
            && now.is_finite()
            && now >= self.due_at()
    }

    pub fn render_prompt(&self) -> String {
        format!("[Heartbeat — recurring instruction, fires every {}]\n{}\n\nIf there is nothing meaningful to do or report for this instruction right now, reply briefly that nothing has changed and stop — do not invent work.",
            format_interval(self.interval_seconds),self.prompt)
    }
}

pub fn store_active_heartbeat_ids(db: &impl StateMetaRepository) -> Option<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for row in db.list_prefix(MetaKey::new(PREFIX).ok()?).ok()? {
        if HeartbeatState::from_json(&row.value)?.status == "active" {
            out.insert(row.key.get(PREFIX.len()..)?.to_owned());
        }
    }
    Some(out)
}

pub fn store_has_active_heartbeat(db: &impl StateMetaRepository) -> bool {
    store_active_heartbeat_ids(db).is_none_or(|ids| !ids.is_empty())
}

type Answer<T> = Result<T, &'static str>;

pub struct HeartbeatManager {
    key: String,
    state: Option<HeartbeatState>,
    raw: Option<String>,
    claim: Option<HeartbeatState>,
}

impl HeartbeatManager {
    pub fn load(db: &impl StateMetaRepository, session: &str) -> Answer<Self> {
        if session.is_empty() {
            return Err("empty session");
        }
        let key = format!("{PREFIX}{session}");
        let raw = db
            .get(MetaKey::new(&key)?)
            .map_err(|_| "heartbeat read failed")?;
        let state = raw
            .as_deref()
            .map(|s| HeartbeatState::from_json(s).ok_or("invalid heartbeat"))
            .transpose()?
            .filter(|s| s.status != "cleared");
        Ok(Self {
            key,
            state,
            raw,
            claim: None,
        })
    }

    pub fn state(&self) -> Option<&HeartbeatState> {
        self.state.as_ref()
    }
    pub fn is_active(&self) -> bool {
        self.state().is_some_and(|s| s.status == "active")
    }
    pub fn has_heartbeat(&self) -> bool {
        self.state()
            .is_some_and(|s| matches!(s.status.as_str(), "active" | "paused"))
    }

    pub fn status_line(&self, now: f64) -> String {
        let Some(s) = self.state() else {
            return "No heartbeat. Set one with /heartbeat every <interval> <prompt>.".into();
        };
        let every = format_interval(s.interval_seconds);
        let fired = if s.fire_count != 0 {
            format!(", fired {}×", s.fire_count)
        } else {
            String::new()
        };
        if self.is_active() {
            format!(
                "♥ Heartbeat (every {every}, next in ~{}s{fired}): {}",
                (s.due_at() - now).max(0.) as u64,
                s.prompt
            )
        } else {
            format!(
                "{}Heartbeat ({}, every {every}{fired}): {}",
                if s.status == "paused" { "⏸ " } else { "" },
                s.status,
                s.prompt
            )
        }
    }

    fn write(&mut self, db: &mut impl StateMetaRepository, next: HeartbeatState) -> Answer<bool> {
        let key = MetaKey::new(&self.key)?;
        let raw = next.to_json();
        if let Some(old) = self.raw.as_deref() {
            if !db
                .replace(key, old, &raw)
                .map_err(|_| "heartbeat write failed")?
            {
                *self = Self::load(db, &self.key[PREFIX.len()..])?;
                return Ok(false);
            }
        } else {
            db.set(key, &raw).map_err(|_| "heartbeat write failed")?;
        }
        self.raw = Some(raw);
        self.state = (next.status != "cleared").then_some(next);
        self.claim = None;
        Ok(true)
    }

    pub fn set(
        &mut self,
        db: &mut impl StateMetaRepository,
        prompt: &str,
        interval: i64,
        now: f64,
    ) -> Answer<bool> {
        if prompt.trim().is_empty() || interval < MIN_INTERVAL_SECONDS || !now.is_finite() {
            return Err("invalid heartbeat");
        }
        self.write(
            db,
            HeartbeatState {
                prompt: prompt.trim().into(),
                interval_seconds: interval,
                status: "active".into(),
                created_at: now,
                last_fired_at: 0.,
                fire_count: 0,
            },
        )
    }

    pub fn set_status(
        &mut self,
        db: &mut impl StateMetaRepository,
        status: &str,
        now: f64,
    ) -> Answer<bool> {
        let Some(mut s) = self.state.clone() else {
            return Ok(false);
        };
        match status {
            "active" if now.is_finite() => s.last_fired_at = now,
            "paused" | "cleared" => {}
            _ => return Err("invalid heartbeat status"),
        }
        s.status = status.into();
        self.write(db, s)
    }

    pub fn due_prompt(
        &mut self,
        db: &mut impl StateMetaRepository,
        now: f64,
    ) -> Answer<Option<String>> {
        let Some(old) = self.state.clone().filter(|s| s.is_due(now)) else {
            return Ok(None);
        };
        let mut next = old.clone();
        next.last_fired_at = now;
        next.fire_count = next.fire_count.checked_add(1).ok_or("heartbeat overflow")?;
        if !self.write(db, next)? {
            return Ok(None);
        }
        let text = old.render_prompt();
        self.claim = Some(old);
        Ok(Some(text))
    }

    pub fn abandon_fire(&mut self, db: &mut impl StateMetaRepository) -> Answer<bool> {
        let Some(old) = self.claim.clone() else {
            return Ok(false);
        };
        self.write(db, old)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    HeartbeatState {
        prompt,
        interval_seconds,
        status => "active",
        created_at => 0.0,
        last_fired_at => 0.0,
        fire_count => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::sqlite::housekeeping::state_meta::SQLiteStateMetaRepository;
    use rusqlite::Connection;

    #[test]
    fn only_one_driver_claims_the_due_turn() {
        assert_eq!(parse_interval("every 1.5 HOURS"), Some(5400));
        assert_eq!(parse_interval("59s"), Some(-1));
        assert_eq!(parse_interval("1.m"), None);
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE state_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .unwrap();
        let mut db = SQLiteStateMetaRepository::new(&mut conn, false);
        let mut a = HeartbeatManager::load(&db, "sid").unwrap();
        a.set(&mut db, "check", 60, 1.).unwrap();
        let mut b = HeartbeatManager::load(&db, "sid").unwrap();
        assert!(a.due_prompt(&mut db, 61.).unwrap().is_some());
        assert!(b.due_prompt(&mut db, 61.).unwrap().is_none());
        assert!(a.abandon_fire(&mut db).unwrap());
        assert!(a.due_prompt(&mut db, 61.).unwrap().is_some());
    }
}
