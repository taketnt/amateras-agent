//! Command front end for profile repair. No writable open may precede the gateway check.
use serde_json::{json, Value};

#[derive(Default)]
pub struct Options {
    pub apply: bool,
    pub yes: bool,
    pub json: bool,
    pub legacy_main: Option<String>,
}

pub struct Finding {
    pub kind: String,
    pub store: String,
    pub subject: String,
    pub detail: String,
    pub action: Option<String>,
    pub reason: Option<String>,
    pub repairable: bool,
}

impl Finding {
    pub fn as_dict(&self) -> Value {
        json!({
            "kind": self.kind, "store": self.store, "subject": self.subject,
            "detail": self.detail, "action": self.action, "reason": self.reason,
        })
    }
}

fn label(kind: &str) -> &str {
    match kind {
        "mislabelled" => "profile_name disagrees with the row's own session key",
        "wrong_store" => "rows in another profile's store",
        "legacy_main" => "legacy agent:main rows inside a named profile's store",
        "stale_receipt" => "local/API receipts an older repair left on agent:main",
        "unclaimed_namespace" => "rows keyed to a profile that does not exist",
        "crossed_parent" => "parent_session_id crossing profile namespaces",
        "routing_stray" => "routing rows outside the default store",
        "routing_unclaimed" => "routing rows for a profile that does not exist",
        "topic_profile_less" => "topic bindings without their bot's profile",
        "voice_profile_less" => "voice-mode entries without their bot's profile",
        "sessions_json_unclaimed" => "sessions.json entries for a profile that does not exist",
        _ => kind,
    }
}

fn report(findings: &[Finding], echo: &mut impl FnMut(String)) {
    let mut groups: Vec<(&str, Vec<&Finding>)> = Vec::new();
    for item in findings {
        if let Some((_, group)) = groups
            .iter_mut()
            .find(|(kind, _)| *kind == item.kind.as_str())
        {
            group.push(item);
        } else {
            groups.push((&item.kind, vec![item]));
        }
    }
    for (kind, rows) in groups {
        echo(format!("\n{} ({})", label(kind), rows.len()));
        for row in rows {
            echo(format!(
                "  [{}] {}\n      {}",
                row.store, row.subject, row.detail
            ));
            if let Some(action) = row.action.as_deref().filter(|s| !s.is_empty()) {
                echo(format!("      → {action}"));
            } else {
                echo(format!(
                    "      ✗ {}",
                    row.reason.as_deref().unwrap_or("report only")
                ));
            }
        }
    }
}

/// The plan owns its session and closes all handles on drop. The host must
/// snapshot every existing store and recheck the repair preconditions on apply.
pub trait RepairPlan {
    fn findings(&self) -> &[Finding];
    fn apply_with_snapshots(&mut self) -> Result<Value, String>;
}

pub trait RepairHost {
    type Plan: RepairPlan;
    fn enumerate_stores(&self) -> Result<Vec<String>, String>;
    fn live_gateway_homes(&self, stores: &[String]) -> Result<Vec<(String, u32)>, String>;
    fn scan_stores(
        &self,
        stores: &[String],
        legacy: &str,
        read_only: bool,
    ) -> Result<Self::Plan, String>;
    fn confirm(&self, repairs: usize) -> Result<bool, String>;
}

pub fn cmd_repair_profiles(
    host: &impl RepairHost,
    args: &Options,
    mut echo: impl FnMut(String),
) -> Result<i32, String> {
    let stores = host.enumerate_stores()?;
    if args.apply {
        let live = host.live_gateway_homes(&stores)?;
        if !live.is_empty() {
            let names: Vec<_> = live
                .iter()
                .map(|(p, pid)| format!("{p} (pid {pid})"))
                .collect();
            return Err(format!(
                "Running gateways for {} can overwrite the repair. Stop them with amateras gateway stop and retry --apply.",
                names.join(", ")
            ));
        }
    }
    let legacy = args
        .legacy_main
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("report");
    let mut plan = host.scan_stores(&stores, legacy, !args.apply)?;
    let rows = plan.findings();
    let repairable = rows.iter().filter(|row| row.repairable).count();
    let findings: Vec<_> = rows.iter().map(Finding::as_dict).collect();
    if !args.json {
        echo(format!(
            "Scanned {} profile stores ({})",
            stores.len(),
            stores.join(", ")
        ));
        if rows.is_empty() {
            echo("No crossed-profile state found.".into());
            return Ok(0);
        }
        report(rows, &mut echo);
    }
    if !args.apply {
        if args.json {
            let out = json!({"stores":stores, "findings":findings, "repairable":repairable});
            echo(format!("{out:#}"));
        } else {
            echo(format!(
                "{repairable} of {} findings can be repaired. Re-run with --apply.",
                rows.len()
            ));
        }
        return Ok(0);
    }
    if repairable == 0 {
        if args.json {
            let out = json!({"findings":findings,"applied":{}});
            echo(format!("{out:#}"));
        } else {
            echo("Nothing to repair.".into());
        }
        return Ok(0);
    }
    if !args.yes && !args.json && !host.confirm(repairable)? {
        echo("Aborted. Nothing was changed.".into());
        return Ok(1);
    }
    let result = plan.apply_with_snapshots()?;
    drop(plan);
    let failures = result["failures"]
        .as_array()
        .ok_or("missing repair outcomes")?;
    if args.json {
        let out = json!({"findings":findings, "applied":result});
        echo(format!("{out:#}"));
    } else {
        if let Some(snapshots) = result["snapshots"].as_object() {
            for (profile, id) in snapshots {
                echo(format!(
                    "  snapshot [{profile}] {}",
                    id.as_str().unwrap_or("FAILED")
                ));
            }
        }
        let totals: Vec<_> = result["totals"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, count)| count.as_i64().unwrap_or_default() != 0)
            .map(|(key, count)| format!("{key}={count}"))
            .collect();
        echo(if totals.is_empty() {
            "Nothing applied.".into()
        } else {
            format!("Applied {}", totals.join(", "))
        });
        for f in failures {
            let text = |key: &str| f[key].as_str().unwrap_or("?");
            echo(format!(
                "  ✗ {} {} ({})",
                text("kind"),
                text("subject"),
                text("error")
            ));
        }
        echo("Re-run without --apply to confirm the stores are clean.".into());
    }
    Ok(i32::from(!failures.is_empty()))
}

pub fn lookup_kind_labels(key: &str) -> Option<&'static str> {
    match key {
        "mislabelled" => Some("profile_name disagrees with the row's own session key"),
        "wrong_store" => Some("rows in another profile's store"),
        "legacy_main" => Some("legacy agent:main rows inside a named profile's store"),
        "stale_receipt" => Some("local/API receipts an older repair left on agent:main"),
        "unclaimed_namespace" => Some("rows keyed to a profile that does not exist"),
        "crossed_parent" => Some("parent_session_id crossing profile namespaces"),
        "routing_stray" => Some("routing rows outside the default store"),
        "routing_unclaimed" => Some("routing rows for a profile that does not exist"),
        "topic_profile_less" => Some("Telegram topic bindings without their bot's profile"),
        "voice_profile_less" => Some("voice-mode entries without their bot's profile"),
        "sessions_json_unclaimed" => {
            Some("sessions.json entries for a profile that does not exist")
        }
        _ => None,
    }
}

crate::native::inputs::required! {
    Failure {
        error,
        kind,
        subject,
    }
    Result {
        failures,
        snapshots,
        totals,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host(bool);
    struct Plan(Vec<Finding>);
    impl RepairPlan for Plan {
        fn findings(&self) -> &[Finding] {
            &self.0
        }
        fn apply_with_snapshots(&mut self) -> Result<Value, String> {
            Ok(json!({"snapshots":{"a":"snapshot"},"totals":{},"failures":[{"kind":"conflict"}]}))
        }
    }
    impl RepairHost for Host {
        type Plan = Plan;
        fn enumerate_stores(&self) -> Result<Vec<String>, String> {
            Ok(vec!["a".into()])
        }
        fn live_gateway_homes(&self, _: &[String]) -> Result<Vec<(String, u32)>, String> {
            Ok(if self.0 {
                vec![("a".into(), 12)]
            } else {
                vec![]
            })
        }
        fn scan_stores(&self, _: &[String], policy: &str, readonly: bool) -> Result<Plan, String> {
            assert_eq!(policy, "report");
            assert!(!self.0 || readonly);
            Ok(Plan(vec![Finding {
                kind: "wrong_store".into(),
                store: "a".into(),
                subject: "id".into(),
                detail: "crossed".into(),
                action: Some("move".into()),
                reason: None,
                repairable: true,
            }]))
        }
        fn confirm(&self, _: usize) -> Result<bool, String> {
            Ok(false)
        }
    }

    #[test]
    fn read_only_by_default_live_gateway_blocks_apply_and_failures_set_exit_code() {
        let mut args = Options {
            json: true,
            ..Default::default()
        };
        let mut out = String::new();
        assert_eq!(cmd_repair_profiles(&Host(true), &args, |s| out = s), Ok(0));
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["repairable"],
            1
        );
        args.apply = true;
        assert!(cmd_repair_profiles(&Host(true), &args, |_| panic!()).is_err());
        assert_eq!(cmd_repair_profiles(&Host(false), &args, |_| {}), Ok(1));
    }
}
