//! Local spawn provenance. All process observations are supplied as a single host snapshot.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

pub const SPAWN_ENV_VAR: &str = "AMATERAS_SPAWN";
pub const LEDGER_FILENAME: &str = "spawn-ledger.json";
pub const REAPABLE_PURPOSES: &[&str] = &["serve", "dashboard", "gateway", "mcp-helper"];

pub fn install_id(canonical_root: &Path) -> String {
    let text = canonical_root.to_string_lossy().to_lowercase();
    format!("{:x}", Sha256::digest(text.as_bytes()))[..12].into()
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpawnTag {
    pub install: String,
    pub purpose: String,
    pub spawner_pid: u32,
    pub spawner_create: Option<f64>,
}

pub fn build_spawn_tag(tag: &SpawnTag) -> Option<String> {
    if tag.install.is_empty()
        || tag.purpose.is_empty()
        || tag.spawner_pid == 0
        || [&tag.install, &tag.purpose]
            .iter()
            .any(|s| s.contains(':') || s.chars().any(char::is_control))
        || tag.spawner_create.is_some_and(|v| !v.is_finite() || v < 0.)
    {
        return None;
    }
    let date = tag
        .spawner_create
        .map(|t| format!("{t:.3}"))
        .unwrap_or_else(|| "-".into());
    Some(format!(
        "v1:{}:{}:{}:{date}",
        tag.install, tag.purpose, tag.spawner_pid
    ))
}

pub fn spawn_env(tag: &SpawnTag) -> Option<BTreeMap<String, String>> {
    Some(BTreeMap::from([(
        SPAWN_ENV_VAR.into(),
        build_spawn_tag(tag)?,
    )]))
}

pub fn parse_spawn_tag(raw: &str) -> Option<SpawnTag> {
    let mut fields = raw.split(':');
    if fields.next()? != "v1" {
        return None;
    }
    let install = fields.next()?.to_owned();
    let purpose = fields.next()?.to_owned();
    let spawner_pid = fields.next()?.parse().ok()?;
    let spawner_create = match fields.next()? {
        "-" => None,
        v => Some(v.parse().ok()?),
    };
    if fields.next().is_some() {
        return None;
    }
    let t = SpawnTag {
        install,
        purpose,
        spawner_pid,
        spawner_create,
    };
    build_spawn_tag(&t)?;
    Some(t)
}

pub fn spawned_by_this_process(tag: &SpawnTag, pid: u32, birth: Option<f64>) -> bool {
    tag.spawner_pid == pid
        && tag
            .spawner_create
            .zip(birth)
            .is_none_or(|(a, b)| (a - b).abs() < 2.)
}

pub fn local_desktop_client(identity: &Value, declared: bool) -> bool {
    declared && identity["provider"] == "local" && identity["native_bootstrap"] == true
}

pub fn read_ledger(text: &str) -> Option<Vec<Value>> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Some(Vec::new());
    }
    let entries: Vec<Value> = serde_json::from_str(text).ok()?;
    Some(entries.into_iter().filter(Value::is_object).collect())
}

pub enum Observation {
    Gone,
    Live {
        created: f64,
        boot_start: Option<f64>,
        zombie: bool,
    },
}

#[derive(Default)]
pub struct Snapshot {
    pub boot_id: Option<String>,
    /// Missing entries mean unknown, never evidence of process exit.
    pub observations: BTreeMap<u32, Observation>,
}

fn pid(entry: &Value, key: &str) -> Option<u32> {
    u32::try_from(entry[key].as_u64()?).ok().filter(|p| *p > 0)
}

impl Snapshot {
    fn matches(&self, row: &Value, parent: bool, strict: bool) -> Option<bool> {
        let (p, t, b) = if parent {
            ("spawner_pid", "spawner_create", "spawner_boot")
        } else {
            ("pid", "create_time", "boot_start")
        };
        let observed = self.observations.get(&pid(row, p)?)?;
        let Observation::Live {
            created,
            boot_start,
            zombie,
        } = observed
        else {
            return Some(false);
        };
        if *zombie {
            return Some(false);
        }
        if !strict {
            if let (Some(a), Some(live)) = (row["boot_id"].as_str(), self.boot_id.as_deref()) {
                if a != live {
                    return Some(false);
                }
                if let (Some(x), Some(y)) = (row[b].as_f64(), *boot_start) {
                    return Some(x == y);
                }
            }
        }
        if !created.is_finite() {
            return None;
        }
        let recorded = row[t].as_f64()?;
        Some(if strict {
            *created == recorded
        } else {
            (*created - recorded).abs() < 2.
        })
    }

    pub fn entry_still_running(&self, row: &Value) -> bool {
        pid(row, "pid").is_some() && self.matches(row, false, false) != Some(false)
    }

    pub fn spawner_is_dead(&self, row: &Value) -> Option<bool> {
        self.matches(row, true, false).map(|alive| !alive)
    }

    pub fn ledger_entries<'a>(
        &self,
        rows: &'a [Value],
        install: Option<&str>,
        verified_only: bool,
    ) -> Vec<&'a Value> {
        rows.iter()
            .filter(|r| {
                install.is_none_or(|id| r["install"] == id)
                    && if verified_only {
                        self.matches(r, false, true) == Some(true)
                    } else {
                        self.entry_still_running(r)
                    }
            })
            .collect()
    }

    /// Candidates are diagnostic only. Revalidate current ownership before any separate action.
    pub fn orphan_candidates(&self, rows: &[Value], install: &str, self_pid: u32) -> Vec<u32> {
        self.ledger_entries(rows, Some(install), true)
            .into_iter()
            .filter_map(|row| {
                let p = pid(row, "pid")?;
                (p != self_pid
                    && REAPABLE_PURPOSES.contains(&row["purpose"].as_str()?)
                    && self.matches(row, false, false) == Some(true)
                    && self.spawner_is_dead(row) == Some(true))
                .then_some(p)
            })
            .collect()
    }

    pub fn append_entry(
        &self,
        rows: &[Value],
        tag: &SpawnTag,
        child: u32,
        registered: f64,
    ) -> Option<Vec<Value>> {
        build_spawn_tag(tag)?;
        if child == 0 || child == tag.spawner_pid || !registered.is_finite() {
            return None;
        }
        let Observation::Live {
            created,
            boot_start,
            zombie: false,
        } = self.observations.get(&child)?
        else {
            return None;
        };
        if !created.is_finite() {
            return None;
        }
        let mut out: Vec<_> = rows
            .iter()
            .filter(|r| pid(r, "pid") != Some(child) && self.entry_still_running(r))
            .cloned()
            .collect();
        out.push(
            json!({"pid":child,"create_time":created,"boot_id":self.boot_id,"boot_start":boot_start,
            "purpose":tag.purpose,"install":tag.install,"spawner_pid":tag.spawner_pid,
            "spawner_create":tag.spawner_create,"registered_at":registered,"argv":""}),
        );
        Some(out)
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_PARENT_PID", InputType::Integer, None),
        Input::new("AMATERAS_PARENT_START_MARKER", InputType::Text, None),
    ]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SpawnTag {
        install,
        purpose,
        spawner_pid,
        spawner_create,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        boot_id,
        create_time,
        pid,
        purpose,
        spawner_create,
        spawner_pid,
    }
}

pub const LEDGER_LOCK_TIMEOUT_S: f64 = 2.0;
pub const SUPERVISOR_RESTART_MIN_UPTIME_S: f64 = 5.0;
pub const SUPERVISOR_IDLE_EXIT_S: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Detail {
        host || "",
        isolated,
        port,
        profile || "",
    }
}

crate::native::inputs::required! {
    Detail {
        port,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Identity {
        native_bootstrap,
        provider,
    }
}

crate::native::inputs::edits! {
    PopenKwargs {
        pop_creationflags remove ["creationflags"] => 0,
    }
}

crate::native::inputs::checks! {
    Detail {
        has_isolated ["isolated"] truthy,
    }
    Entry {
        purpose_is_not_mcp_helper ["purpose"] ne => "mcp-helper",
        spawner_pid_is_null ["spawner_pid"] eq => null,
    }
    Identity {
        native_bootstrap_is_true ["native_bootstrap"] eq => true,
        provider_is_local ["provider"] eq => "local",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_reuse_and_missing_evidence() {
        let tag = parse_spawn_tag("v1:abc:gateway:7:3.000").unwrap();
        assert_eq!(build_spawn_tag(&tag).unwrap(), "v1:abc:gateway:7:3.000");
        let mut snap = Snapshot::default();
        snap.observations.insert(
            8,
            Observation::Live {
                created: 4.,
                boot_start: None,
                zombie: false,
            },
        );
        let rows = snap.append_entry(&[], &tag, 8, 5.).unwrap();
        assert!(snap.orphan_candidates(&rows, "abc", 9).is_empty());
        snap.observations.insert(7, Observation::Gone);
        assert_eq!(snap.orphan_candidates(&rows, "abc", 9), [8]);
        snap.observations.insert(
            8,
            Observation::Live {
                created: 25.,
                boot_start: None,
                zombie: false,
            },
        );
        assert!(!snap.entry_still_running(&rows[0]));
    }
}
