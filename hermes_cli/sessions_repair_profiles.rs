//! Conservative profile repair plan over the existing SQLite administration API.
use super::sessions_cmd_repair_profiles::{Finding, RepairPlan};
use crate::persistence::{
    core::{
        admin::{Facts, ProfileRepairAdmin},
        keys::session_key_profile,
    },
    sqlite::admin::profile_repair::SQLiteProfileRepairAdmin,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Store {
    pub profile: String,
    pub home: PathBuf,
}

impl Store {
    pub fn db_path(&self) -> PathBuf {
        self.home.join("state.db")
    }
}

pub fn enumerate_stores(root: &Path) -> std::io::Result<Vec<Store>> {
    let root = root.canonicalize()?;
    let mut stores = vec![Store {
        profile: "default".into(),
        home: root.clone(),
    }];
    let profiles = root.join("profiles");
    if profiles.is_symlink() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    if !profiles.try_exists()? {
        return Ok(stores);
    }
    for entry in std::fs::read_dir(profiles)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if entry.file_type()?.is_dir() && name != "default" && !name.starts_with('.') {
            stores.push(Store {
                profile: name,
                home: entry.path(),
            });
        }
    }
    stores[1..].sort_by(|a, b| a.profile.cmp(&b.profile));
    Ok(stores)
}

pub fn ledgered_lineages(rows: &[Facts]) -> BTreeSet<String> {
    let mut held: BTreeSet<_> = rows
        .iter()
        .filter(|r| r.get("ledgered") == Some(&Value::Bool(true)))
        .filter_map(|r| field(r, "id"))
        .map(str::to_owned)
        .collect();
    let ids: BTreeSet<_> = rows.iter().filter_map(|r| field(r, "id")).collect();
    loop {
        let old = held.len();
        for row in rows {
            let (Some(id), Some(parent)) = (field(row, "id"), field(row, "parent_session_id"))
            else {
                continue;
            };
            if ids.contains(parent) && (held.contains(id) || held.contains(parent)) {
                held.insert(parent.to_owned());
                held.insert(id.to_owned());
            }
        }
        if old == held.len() {
            return held;
        }
    }
}

fn field<'a>(row: &'a Facts, name: &str) -> Option<&'a str> {
    row.get(name)?.as_str().filter(|s| !s.is_empty())
}

type Stores = BTreeMap<String, SQLiteProfileRepairAdmin>;

/// The lease must prevent gateway restarts and competing writers until dropped.
pub trait SnapshotHost {
    type Lease;
    fn exclusive(&self, homes: &[PathBuf]) -> Result<Self::Lease, String>;
    fn snapshot(&self, path: &Path) -> Result<String, String>;
}

pub struct Plan<H> {
    stores: Stores,
    standalone: BTreeSet<String>,
    legacy: String,
    rows: Vec<Finding>,
    host: H,
    read_only: bool,
    applied: bool,
}

fn finding(kind: &str, store: &str, id: &str, detail: &str, action: Option<&str>) -> Finding {
    Finding {
        kind: kind.into(),
        store: store.into(),
        subject: id.into(),
        detail: detail.into(),
        action: action.map(str::to_owned),
        reason: action.is_none().then(|| "manual review required".into()),
        repairable: action.is_some(),
    }
}

fn inspect(
    stores: &Stores,
    standalone: &BTreeSet<String>,
    legacy: &str,
) -> Result<Vec<Finding>, String> {
    let mut rows = Vec::new();
    for (name, db) in stores {
        if db.path().is_symlink() {
            return Err("profile store is a symlink".into());
        }
        if !db.path().try_exists().map_err(|e| e.to_string())? {
            continue;
        }
        let groups = db
            .find_crossed_profile_sessions(name)
            .map_err(|_| "profile scan failed")?;
        let foreign = groups.get("foreign").map(Vec::as_slice).unwrap_or_default();
        let held = ledgered_lineages(foreign);
        let mut misplaced = BTreeSet::new();
        for row in foreign {
            let id = field(row, "id").ok_or("invalid session")?;
            let owner = field(row, "key_profile").ok_or("invalid namespace")?;
            misplaced.insert(id);
            if owner == "default" && standalone.contains(name) {
                continue;
            }
            let detail = format!("session key belongs to {owner}");
            if owner == "default" {
                rows.push(finding(
                    "legacy_main",
                    name,
                    id,
                    &detail,
                    (legacy == "rekey").then_some("rekey to the owning profile"),
                ));
            } else if !stores.contains_key(owner) {
                rows.push(finding("unclaimed_namespace", name, id, &detail, None));
            } else {
                let detail = if held.contains(id) {
                    "lineage has durable worker or admission history"
                } else {
                    &detail
                };
                rows.push(finding("wrong_store", name, id, detail, None));
            }
        }
        for (group, kind, action) in [
            (
                "mislabelled",
                "mislabelled",
                "relabel to the session key profile",
            ),
            ("crossed_parents", "crossed_parent", "sever crossed parent"),
        ] {
            for row in groups.get(group).into_iter().flatten() {
                let id = field(row, "id").ok_or("invalid session")?;
                if !misplaced.contains(id) {
                    rows.push(finding(
                        kind,
                        name,
                        id,
                        &Value::Object(row.clone()).to_string(),
                        Some(action),
                    ));
                }
            }
        }
        if standalone.contains(name) {
            continue;
        }
        if name != "default" {
            for id in db
                .stale_legacy_receipt_ids(name)
                .map_err(|_| "receipt scan failed")?
            {
                rows.push(finding(
                    "stale_receipt",
                    name,
                    &id,
                    "stale main receipt",
                    Some("rekey receipt"),
                ));
            }
        }
        for route in db
            .list_gateway_routing_rows()
            .map_err(|_| "routing scan failed")?
        {
            let Some(key) = field(&route, "session_key") else {
                continue;
            };
            let Some(profile) = session_key_profile(key) else {
                continue;
            };
            if !stores.contains_key(profile) {
                rows.push(finding(
                    "routing_unclaimed",
                    name,
                    key,
                    "unclaimed namespace",
                    None,
                ));
            } else if name != "default" {
                rows.push(finding(
                    "routing_stray",
                    name,
                    key,
                    "routing index belongs to default store",
                    None,
                ));
            }
        }
    }
    Ok(rows)
}

pub fn scan_stores<H: SnapshotHost>(
    stores: BTreeMap<String, SQLiteProfileRepairAdmin>,
    standalone: BTreeSet<String>,
    legacy: &str,
    read_only: bool,
    host: H,
) -> Result<Plan<H>, String> {
    if !matches!(legacy, "report" | "rekey" | "move") || !stores.contains_key("default") {
        return Err("invalid profile repair scope".into());
    }
    let rows = inspect(&stores, &standalone, legacy)?;
    Ok(Plan {
        stores,
        standalone,
        legacy: legacy.into(),
        rows,
        host,
        read_only,
        applied: false,
    })
}

impl<H: SnapshotHost> RepairPlan for Plan<H> {
    fn findings(&self) -> &[Finding] {
        &self.rows
    }

    fn apply_with_snapshots(&mut self) -> Result<Value, String> {
        if self.read_only || self.applied {
            return Err("repair plan is not writable".into());
        }
        let paths = self
            .stores
            .values()
            .map(|db| db.path().to_owned())
            .collect::<Vec<_>>();
        let _lease = self.host.exclusive(&paths)?;
        let current = inspect(&self.stores, &self.standalone, &self.legacy)?;
        if !self
            .rows
            .iter()
            .map(Finding::as_dict)
            .eq(current.iter().map(Finding::as_dict))
        {
            return Err("repair plan changed; review again".into());
        }
        let mut snapshots = BTreeMap::new();
        for (name, db) in &self.stores {
            if db.path().try_exists().map_err(|e| e.to_string())? {
                let snapshot = self.host.snapshot(db.path())?;
                if snapshot.trim().is_empty() {
                    return Err("missing snapshot".into());
                }
                snapshots.insert(name.clone(), snapshot);
            }
        }
        self.applied = true;
        let mut totals = BTreeMap::<&str, u64>::new();
        let mut failures = Vec::new();
        for row in self.rows.iter().filter(|r| r.repairable) {
            let db = self.stores.get_mut(&row.store).ok_or("missing profile")?;
            let ids = std::slice::from_ref(&row.subject);
            let (label, result) = match row.kind.as_str() {
                "mislabelled" => ("relabelled", db.relabel_sessions_to_key_profile(ids)),
                "crossed_parent" => ("severed", db.sever_crossed_parents(ids)),
                "stale_receipt" | "legacy_main" => {
                    ("rekeyed", db.rekey_legacy_main_sessions(ids, &row.store))
                }
                _ => return Err("unsupported repair".into()),
            };
            match result {
                Ok(n) => *totals.entry(label).or_default() += n,
                Err(_) => failures
                    .push(json!({"kind":row.kind,"subject":row.subject,"error":"repair refused"})),
            }
        }
        Ok(json!({"snapshots":snapshots,"totals":totals,"failures":failures}))
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        ledgered,
        parent_session_id,
    }
}

crate::native::inputs::required! {
    Crossed {
        crossed_parents,
        foreign,
        mislabelled,
    }
    Current {
        entry_json,
        scope,
        session_key,
        updated_at,
    }
    Payload {
        messages,
        session,
    }
    Row {
        id,
        key_profile,
        message_count,
        parent_profile,
        parent_session_id,
        profile_name,
        scope,
        session_key,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Owners {
        default_field ["default"],
    }
}

crate::native::inputs::checks! {
    Row {
        has_ledgered ["ledgered"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ledger_holds_the_whole_lineage() {
        let rows = [
            json!({"id":"a"}),
            json!({"id":"b","parent_session_id":"a"}),
            json!({"id":"c","parent_session_id":"b","ledgered":true}),
            json!({"id":"d"}),
        ]
        .map(|v| v.as_object().unwrap().clone());
        assert_eq!(
            ledgered_lineages(&rows),
            BTreeSet::from(["a".into(), "b".into(), "c".into()])
        );
    }

    #[test]
    fn missing_databases_remain_absent() {
        let path = std::env::temp_dir()
            .join(format!("amateras-absent-profile-{}", std::process::id()))
            .join("state.db");
        let stores = BTreeMap::from([(
            "default".into(),
            SQLiteProfileRepairAdmin::new(path.clone()),
        )]);
        assert!(inspect(&stores, &BTreeSet::new(), "report")
            .unwrap()
            .is_empty());
        assert!(!path.exists());
    }
}
