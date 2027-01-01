//! Account for maintenance and fleet verification after a committed checkout.
use super::{
    update_cmd_fleet_verify::{verify_fleet_after_update, Restart},
    update_inventory::{Pids, UpdatePlan},
    update_receipt::{UpdateReceipt, BUILD_FOLLOWUPS, TAIL_FOLLOWUPS},
};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Observations {
    pub restart: Restart,
    pub rows: Vec<Value>,
    pub main_pids: BTreeMap<String, Pids>,
}

pub trait FinishHost {
    /// Record each deferred operation and return whether SQLite maintenance is safe.
    fn maintenance(&mut self, run: &mut UpdateReceipt) -> Result<bool, String>;
    fn write_source_stamp(&mut self) -> Result<(), String>;
    fn clear_completion(&mut self) -> Result<(), String>;
    fn gateway_committed(&mut self) -> Result<(), String>;
    fn refresh_launch_files(&mut self) -> Result<(), String>;
    fn observe_fleet(&mut self, plan: &UpdatePlan, complete: bool) -> Result<Observations, String>;
}

pub fn finish_update(
    run: &mut UpdateReceipt,
    plan: &UpdatePlan,
    gateway: bool,
    at: &str,
    host: &mut impl FinishHost,
) {
    let safe = match host.maintenance(run) {
        Ok(safe) => safe,
        Err(reason) => {
            run.followup("maintenance", &reason, at);
            false
        }
    };
    let build = if run.owes(BUILD_FOLLOWUPS) {
        "failed"
    } else {
        "success"
    };
    run.stage("build", build, at);
    if !run.owes(TAIL_FOLLOWUPS) {
        if let Err(reason) = host.write_source_stamp() {
            run.step("source_stamp", false, &reason, at);
        }
        if let Err(reason) = host.clear_completion() {
            run.followup("completion", &reason, at);
        }
    }
    if gateway {
        if let Err(reason) = host.gateway_committed() {
            run.followup("gateway_status", &reason, at);
        }
    }
    if let Err(reason) = host.refresh_launch_files() {
        run.followup("launchers", &reason, at);
    }
    match host.observe_fleet(plan, safe && !run.owes(TAIL_FOLLOWUPS)) {
        Ok(mut obs) => {
            let result =
                verify_fleet_after_update(&mut obs.restart, plan, &obs.rows, &obs.main_pids);
            if let Some(reason) = result["follow_up"]["reason"].as_str() {
                run.followup("gateway_restart", reason, at);
            }
            run.fleet_result(&obs.rows, result);
        }
        Err(reason) => run.followup("gateway_restart", &reason, at),
    }
}

crate::native::inputs::fields! {
    Request {
        desktop,
        gateway_mode,
        plan,
        pm_receipt,
        pre_update_snapshot_id,
        pre_update_version,
        receipt,
        restart_update => false,
        windows_resume,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        runtimes => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Terminal {
        outcome,
    }
}

crate::native::inputs::required! {
    Request {
        argv,
        assume_yes,
        gateway_mode,
        root,
        update_id,
    }
}

crate::native::inputs::assign! {
    Values {
        set_runtimes ["runtimes"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct Host(Vec<&'static str>);
    impl FinishHost for Host {
        fn maintenance(&mut self, _: &mut UpdateReceipt) -> Result<bool, String> {
            Ok(true)
        }
        fn write_source_stamp(&mut self) -> Result<(), String> {
            self.0.push("stamp");
            Ok(())
        }
        fn clear_completion(&mut self) -> Result<(), String> {
            self.0.push("clear");
            Ok(())
        }
        fn gateway_committed(&mut self) -> Result<(), String> {
            self.0.push("gateway");
            Ok(())
        }
        fn refresh_launch_files(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn observe_fleet(
            &mut self,
            _: &UpdatePlan,
            complete: bool,
        ) -> Result<Observations, String> {
            self.0.push(if complete { "complete" } else { "pending" });
            Err("unverified".into())
        }
    }

    #[test]
    fn pending_migration_does_not_misreport_a_failed_build() {
        let mut run = UpdateReceipt::begin("one", "now", json!({})).unwrap();
        run.followup("config_migration", "retry", "now");
        let mut host = Host::default();
        finish_update(&mut run, &UpdatePlan::default(), true, "later", &mut host);
        assert_eq!(host.0, ["gateway", "pending"]);
        assert_eq!(run.data()["stages"][0]["outcome"], "success");
        assert!(run.owes(&["gateway_restart"]));
    }

    #[test]
    fn stamp_precedes_gateway_notification() {
        let mut run = UpdateReceipt::begin("two", "now", json!({})).unwrap();
        let mut host = Host::default();
        finish_update(&mut run, &UpdatePlan::default(), true, "later", &mut host);
        assert_eq!(host.0, ["stamp", "clear", "gateway", "complete"]);
        assert_eq!(
            run.finalize("success", "end", json!({})).unwrap()["outcome"],
            "success"
        );
    }
}
