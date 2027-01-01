use super::kanban_watchers_common::{boards, cap_int, integer, Board, SingletonLock};
use rusqlite::Connection;
use serde_json::Value;
use std::{collections::HashMap, path::PathBuf, time::SystemTime};

#[derive(Clone, Debug, Default)]
pub struct Caps {
    pub max_spawn: Option<i64>,
    pub max_in_progress: Option<i64>,
    pub max_in_progress_per_profile: Option<i64>,
}
impl Caps {
    fn parse(k: &Value, memory_default: Option<i64>) -> Result<Self, &'static str> {
        let positive = |name: &str| {
            if k[name].is_null() {
                Ok(None)
            } else {
                cap_int(&k[name]).map(Some).ok_or("invalid_limit")
            }
        };
        let max_spawn = if k["max_spawn"].is_null() {
            None
        } else {
            Some(k["max_spawn"].as_i64().ok_or("invalid_max_spawn")?)
        };
        Ok(Self {
            max_spawn,
            max_in_progress: positive("max_in_progress")?.or(memory_default),
            max_in_progress_per_profile: positive("max_in_progress_per_profile")?,
        })
    }
}

pub struct Settings {
    pub interval: f64,
    pub caps: Caps,
    pub failure_limit: i64,
    pub stale_timeout_seconds: i64,
    pub reconcile_orphans: bool,
    pub default_assignee: Option<String>,
}
impl Settings {
    pub fn resolve(
        k: &Value,
        memory_default: Option<i64>,
        default_failure_limit: i64,
    ) -> Result<Self, &'static str> {
        let raw = &k["dispatch_interval_seconds"];
        let interval = raw
            .as_f64()
            .or_else(|| raw.as_str()?.trim().parse().ok())
            .filter(|v| v.is_finite() && *v != 0.)
            .unwrap_or(60.)
            .max(1.);
        Ok(Self {
            interval,
            caps: Caps::parse(k, memory_default)?,
            failure_limit: cap_int(&k["failure_limit"]).unwrap_or(default_failure_limit.max(1)),
            stale_timeout_seconds: integer(&k["dispatch_stale_timeout_seconds"]).unwrap_or(0),
            reconcile_orphans: k["reconcile_orphans"].as_bool().unwrap_or(true),
            default_assignee: k["default_assignee"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        })
    }
    pub fn refresh_caps(
        &mut self,
        raw: &Value,
        loaded: &Value,
        managed: &Value,
        stable: bool,
        memory_default: Option<i64>,
    ) -> Result<(), &'static str> {
        let k = &loaded["kanban"];
        if !stable
            || raw.as_object().is_none_or(|m| m.is_empty())
            || !k.is_object()
            || raw.get("kanban").is_some_and(|v| !v.is_object())
        {
            return Err("untrusted_read");
        }
        for key in [
            "max_spawn",
            "max_in_progress",
            "max_in_progress_per_profile",
        ] {
            if managed["kanban"].get(key).is_none()
                && !raw["kanban"][key].is_null()
                && k[key].is_null()
            {
                return Err("lost_setting");
            }
        }
        self.caps = Caps::parse(k, memory_default)?;
        Ok(())
    }
}

type Fingerprint = (PathBuf, Option<SystemTime>, Option<u64>);
fn fingerprint(board: &Board) -> Fingerprint {
    let stat = board.path.metadata().ok();
    (
        board
            .path
            .canonicalize()
            .unwrap_or_else(|_| board.path.clone()),
        stat.as_ref().and_then(|s| s.modified().ok()),
        stat.map(|s| s.len()),
    )
}
pub trait DispatchHost {
    /// Includes task leases, per-profile capacity, stale worker recovery and breaker policy.
    fn dispatch_once(
        &mut self,
        board: &Board,
        db: &mut Connection,
        settings: &Settings,
    ) -> rusqlite::Result<usize>;
    fn ready(&self, db: &Connection, review: bool) -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE status='ready' OR (?1 AND status='review'))",
            [review],
            |r| r.get(0),
        )
    }
}

pub struct Dispatcher {
    pub settings: Settings,
    disabled: HashMap<String, (Fingerprint, f64)>,
}
impl Dispatcher {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            disabled: HashMap::new(),
        }
    }
    pub fn tick(
        &mut self,
        _lock: &SingletonLock,
        list: &[Board],
        now: f64,
        host: &mut impl DispatchHost,
    ) -> Vec<(String, rusqlite::Result<Option<usize>>)> {
        boards(list)
            .into_iter()
            .map(|b| {
                let fp = fingerprint(b);
                if self
                    .disabled
                    .get(&b.slug)
                    .is_some_and(|(old, at)| *old == fp && now - at < 300.)
                {
                    return (b.slug.clone(), Ok(None));
                }
                self.disabled.remove(&b.slug);
                let result = b
                    .open(true)
                    .and_then(|mut db| host.dispatch_once(b, &mut db, &self.settings));
                if let Err(e) = &result {
                    let msg = e.to_string().to_ascii_lowercase();
                    if msg.contains("file is not a database")
                        || msg.contains("database disk image is malformed")
                    {
                        self.disabled.insert(b.slug.clone(), (fp, now));
                    }
                }
                (b.slug.clone(), result.map(Some))
            })
            .collect()
    }
    pub fn ready_nonempty(&self, list: &[Board], review: bool, host: &impl DispatchHost) -> bool {
        boards(list).into_iter().any(|b| {
            !self.disabled.contains_key(&b.slug)
                && b.open(false)
                    .and_then(|db| host.ready(&db, review))
                    .unwrap_or(false)
        })
    }
    /// Return a bounded list for explicit review. This never invokes a model.
    pub fn triage_candidates(&self, list: &[Board], limit: i64) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for b in boards(list) {
            let left = limit.saturating_sub(out.len() as i64);
            if left <= 0 {
                break;
            }
            if self.disabled.contains_key(&b.slug) {
                continue;
            }
            let Ok(db) = b.open(false) else { continue };
            let Ok(mut stmt) = db.prepare(
                "SELECT id FROM tasks WHERE status='triage' ORDER BY created_at,id LIMIT ?",
            ) else {
                continue;
            };
            let Ok(rows) = stmt.query_map([left], |r| r.get::<_, String>(0)) else {
                continue;
            };
            out.extend(rows.flatten().map(|id| (b.slug.clone(), id)));
        }
        out
    }
}

crate::hermes_cli::config::readers! {
    KanbanCfg {
        max_spawn,
        dispatch_stale_timeout_seconds => 0,
        default_assignee,
        reconcile_orphans => true,
    }
    Cfg {
        kanban,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct DispatcherSettings {
        interval: f64,
        max_spawn: serde_json::Value,
        max_in_progress: Option<i64>,
        failure_limit: i64,
        stale_timeout_seconds: i64,
        reconcile_orphans: bool,
        default_assignee: Option<String>,
        max_in_progress_per_profile: Option<i64>,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    KanbanCfg {
        default_assignee || "",
    }
    Raw {
        kanban || {},
    }
}

crate::native::inputs::required! {
    Raw {
        kanban,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Raw {
        kanban ["kanban"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        kanban,
    }
    KanbanCfg {
        dispatch_stale_timeout_seconds => 0,
        max_spawn,
        reconcile_orphans => true,
    }
}
