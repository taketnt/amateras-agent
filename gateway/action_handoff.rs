//! Restart identity checks. The process manager owns the home lock and lifecycle.
use crate::utils::files::atomic_json_write;
use serde_json::{json, Value};
use std::path::Path;
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Identity(i32, i64);
impl Identity {
    pub fn new(pid: i32, start: i64) -> Option<Self> {
        (pid > 0 && start >= 0).then_some(Self(pid, start))
    }
    fn parse(v: &Value) -> Option<Self> {
        let [pid, start] = v.as_array()?.as_slice() else {
            return None;
        };
        Self::new(pid.as_i64()?.try_into().ok()?, start.as_i64()?)
    }
    fn value(self) -> Value {
        json!([self.0, self.1])
    }
}
pub struct RestartRecord {
    action: Identity,
    spawner: Identity,
    spawned_at: f64,
    successor: Option<Identity>,
}
impl RestartRecord {
    pub fn track_restart(
        action: Identity,
        spawner: Identity,
        now: f64,
        owns_target: bool,
    ) -> Option<Self> {
        (owns_target && (0.0..=9007199254740992.0).contains(&now)).then_some(Self {
            action,
            spawner,
            spawned_at: now,
            successor: None,
        })
    }
    pub fn read(path: &Path) -> Option<Self> {
        let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let mut r = Self::track_restart(
            Identity::parse(&v["action"])?,
            Identity::parse(&v["spawner"])?,
            v["spawned_at"].as_f64()?,
            true,
        )?;
        if !v["successor"].is_null() {
            r.successor = Some(Identity::parse(&v["successor"])?);
        }
        Some(r)
    }
    pub fn write_locked(&self, path: &Path) -> std::io::Result<()> {
        atomic_json_write(
            path,
            &json!({"action":self.action.value(),"spawner":self.spawner.value(),"spawned_at":self.spawned_at,"successor":self.successor.map(Identity::value)}),
        )
    }
    fn may_succeed(&self, me: Identity, now: f64) -> bool {
        me != self.spawner
            && (0.0..=600.0).contains(&(now - self.spawned_at))
            && me.1 >= self.action.1
    }
    pub fn bind_restart_record(&mut self, me: Identity, now: f64, owns_home: bool) -> bool {
        if !owns_home || self.successor.is_some() || !self.may_succeed(me, now) {
            return false;
        }
        self.successor = Some(me);
        true
    }
    pub fn restart_successor_result(
        &self,
        me: Identity,
        now: f64,
        owns_home: bool,
        live: impl FnOnce(i32) -> Option<Identity>,
    ) -> Option<Value> {
        if !owns_home || self.successor != Some(me) || !self.may_succeed(me, now) {
            return None;
        }
        let pid = self.action.0;
        Some(if me != self.action && live(pid) == Some(self.action) {
            json!({"pid":pid,"exit_code":null,"running":true})
        } else {
            json!({"pid":pid,"exit_code":0})
        })
    }
    pub fn remove_on_failure(&self, child: Identity, exit_code: i32) -> bool {
        exit_code != 0 && self.action == child
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        action,
        spawned_at,
        spawner,
        successor,
    }
}

pub const RESTART_RECORD_TTL_SECONDS: f64 = 600.0;

crate::native::inputs::required! {
    Record {
        action,
        spawned_at,
        spawner,
    }
}

crate::native::inputs::checks! {
    Record {
        successor_is_null ["successor"] eq => null,
    }
}
