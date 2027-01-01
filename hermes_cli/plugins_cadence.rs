//! Timing and cache operations for explicitly checked local plugin installations.
use super::plugins_provenance::read_sidecar_rows;
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub const DEFAULT_INTERVAL_HOURS: f64 = 24.;

pub fn marker_path(home: &Path) -> PathBuf {
    home.join("plugin-update-checks/last-run")
}
pub fn results_path(home: &Path) -> PathBuf {
    home.join("plugin-update-checks/results.json")
}
pub fn snapshot_installs(plugins_dir: &Path) -> Map<String, Value> {
    read_sidecar_rows(plugins_dir)
}

pub fn check_interval_hours(config: &Value) -> f64 {
    let v = &config["plugins"]["auto_update_check_hours"];
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(DEFAULT_INTERVAL_HOURS)
        .max(0.)
}

pub fn check_due(now: f64, last: Option<f64>, hours: f64) -> bool {
    now.is_finite()
        && hours.is_finite()
        && hours > 0.
        && last.is_none_or(|t| t.is_finite() && now - t >= hours * 3600.)
}

pub fn install_fingerprint(record: &Value) -> Option<Value> {
    record.as_object()?;
    Some(
        json!({"source":record["source"],"revision":record["revision"],"pinned":record["pinned"] == true}),
    )
}

/// Build local cache rows; the caller controls persistence. Do not include transport responses.
pub fn record_check_results(results: &[Value], installs: &Map<String, Value>) -> Vec<Value> {
    results.iter().filter_map(|r| {
        let name = r["name"].as_str()?;
        let checked = installs.get(name).and_then(install_fingerprint);
        Some(json!({"name":name,"class":r["class"],"update_available":r["update_available"] == true,
            "latest":r["latest"].as_str(),"checked_install":checked}))
    }).collect()
}

pub fn cached_git_updates(
    rows: &[Value],
    installs: &Map<String, Value>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for row in rows {
        if row["class"] != "git" || row["update_available"] != true {
            continue;
        }
        let Some(name) = row["name"].as_str() else {
            continue;
        };
        let Some(latest) = row["latest"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(current) = installs.get(name).and_then(install_fingerprint) else {
            continue;
        };
        if current["pinned"] != true && current == row["checked_install"] {
            out.insert(name.into(), latest.into());
        }
    }
    out
}

pub fn pending_notices(outcomes: &[Value], already_told: &Value) -> Vec<Value> {
    outcomes
        .iter()
        .filter_map(|o| {
            let name = o["name"].as_str()?;
            let status = o["status"].as_str()?;
            if !matches!(status, "needs_review" | "needs_amateras" | "failed")
                || already_told[name] == json!([status, o["latest"]])
            {
                return None;
            }
            Some(json!({"name":name,"status":status,"latest":o["latest"].as_str()}))
        })
        .collect()
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pinned,
        revision,
        source,
    }
    Row {
        checked_install,
        class,
        latest,
        name,
        update_available,
    }
}

crate::native::inputs::required! {
    Current {
        pinned,
    }
    Outcome {
        name,
    }
    Row {
        latest,
        name,
    }
}

crate::native::inputs::checks! {
    Record {
        pinned_is_true ["pinned"] eq => true,
    }
    Row {
        class_is_not_git ["class"] ne => "git",
        update_available_is_not_true ["update_available"] ne => true,
    }
}

/// Cache only verified public Git revision hints. A stale hint must not
/// survive a new check that reports a held or unavailable revision.
pub fn profile_check_cache(rows: &[Value], installs: &Map<String, Value>) -> Vec<Value> {
    let eligible: Vec<_> = rows
        .iter()
        .filter(|row| {
            let Some(name) = row["name"].as_str() else {
                return false;
            };
            let Some(old) = installs.get(name) else {
                return false;
            };
            let source = old["source"].as_str().unwrap_or_default();
            let (repo, subdir) = source
                .split_once('#')
                .map_or((source, None), |(s, d)| (s, Some(d)));
            !repo.contains(['@', '?'])
                && super::plugins_cmd_git::canonical_source(repo, subdir).as_deref() == Ok(source)
                && old["revision"]
                    .as_str()
                    .is_some_and(super::plugin_catalog::exact_sha)
                && old["held_with_ref"] != true
                && old["pinned"] == false
                && row["held"] != true
                && row["needs_fixing"].is_null()
        })
        .cloned()
        .collect();
    record_check_results(&eligible, installs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_cannot_recommend_a_changed_install() {
        let mut installs = Map::new();
        installs.insert("p".into(), json!({"source":"repo","revision":"one"}));
        let rows = record_check_results(
            &[json!({"name":"p","class":"git","latest":"two","update_available":true})],
            &installs,
        );
        assert_eq!(cached_git_updates(&rows, &installs)["p"], "two");
        installs["p"]["pinned"] = json!(true);
        assert!(cached_git_updates(&rows, &installs).is_empty());
        assert!(check_due(3600., Some(0.), 1.));
        assert!(!check_due(3600., None, 0.));
    }
}
