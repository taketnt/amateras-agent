//! Buffered diagnostic entry point. All collection and persistence is caller-controlled.
use super::doctor_config::{check_config, repair_drift};
use super::doctor_connectivity::{check_api_connectivity, ProbeHost};
use super::doctor_live::maybe_run_live_checks;
use super::doctor_platform::{check_platform, PlatformFacts};
use super::doctor_report::{Finding, Report};
use super::doctor_state::{check_state, StateFacts};
use super::doctor_tools::{check_tools, ToolFacts};
use super::doctor_web_surface::{check_web_surface, Facts};
use serde_json::Value;

#[derive(Default)]
pub struct DoctorInput {
    pub config: Value,
    pub env: Value,
    pub platform: Option<PlatformFacts>,
    pub state: Option<StateFacts>,
    pub tools: Option<ToolFacts>,
    /// Public, already redacted ownership metadata only.
    pub web_surface: Option<Facts>,
    pub connectivity: bool,
    pub live: bool,
}

pub struct Outcome {
    pub report: Report,
    pub finding: Finding,
    pub exit_code: i32,
}

/// Caller must supply a previously authorized local transaction. Never print staged values.
pub fn fix_configuration(
    input: &mut DoctorInput,
    authorized: bool,
    commit_local: impl FnOnce(&Value, &Value) -> bool,
) -> Result<usize, &'static str> {
    if !authorized {
        return Err("repair not authorized");
    }
    let mut raw = input.config.clone();
    let mut env = input.env.clone();
    let fixed = repair_drift(&mut raw, &mut env);
    if fixed > 0 {
        if !commit_local(&raw, &env) {
            return Err("configuration not committed");
        }
        input.config = raw;
        input.env = env;
    }
    Ok(fixed)
}

pub fn ack_advisory(
    id: &str,
    known: &[&str],
    authorized: bool,
    save: impl FnOnce(&str) -> bool,
) -> i32 {
    if id.is_empty() || !known.contains(&id) {
        return 2;
    }
    i32::from(!authorized || !save(id))
}

pub fn print_summary(r: &mut Report, total: &Finding) -> i32 {
    let remaining = total.issues.len() + total.manual_issues.len();
    r.section("Summary");
    if total.fixed != 0 {
        r.check_info(&format!("Fixed {} issue(s)", total.fixed));
    }
    if remaining == 0 {
        r.check_info("No actionable issues in the completed checks");
        return 0;
    }
    r.check_warn("Issues to address", &remaining.to_string());
    for (index, issue) in total.issues.iter().chain(&total.manual_issues).enumerate() {
        r.check_info(&format!("{}. {issue}", index + 1));
    }
    1
}

pub fn run_doctor(input: DoctorInput, probes: Option<&dyn ProbeHost>) -> Outcome {
    let mut report = Report::default();
    let mut finding = Finding::default();
    report.section("Amateras Doctor");
    if let Some(facts) = input.platform {
        finding.merge(check_platform(&mut report, &facts));
    } else {
        report.check_info("Platform checks skipped");
    }
    report.section("Configuration Files");
    finding.merge(check_config(&mut report, &input.config, &input.env));
    report.section("State and Sessions");
    if let Some(facts) = input.state {
        finding.merge(check_state(&mut report, &input.config, &facts));
    } else {
        report.check_info("Storage checks skipped");
    }
    if let Some(facts) = input.web_surface {
        finding.merge(check_web_surface(&mut report, || Ok(facts)));
    }
    report.section("External Tools");
    if let Some(facts) = input.tools {
        finding.merge(check_tools(&mut report, &input.config, &facts));
    } else {
        report.check_info("Tool checks skipped");
    }
    report.section("API Connectivity");
    if let Some(host) = probes.filter(|_| input.connectivity) {
        finding.merge(check_api_connectivity(&mut report, &input.config, host));
    } else {
        report.check_info("Connectivity checks skipped");
    }
    finding.merge(maybe_run_live_checks(
        &mut report,
        &input.config,
        input.live,
        probes,
    ));
    let exit_code = print_summary(&mut report, &finding);
    Outcome {
        report,
        finding,
        exit_code,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        error,
        logged_in,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    MinimaxStatus {
        region => "global",
    }
}

crate::native::inputs::required! {
    Status {
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unavailable_or_failed_commit_never_changes_snapshot() {
        let mut input = DoctorInput {
            config: json!({"provider":"custom"}),
            ..Default::default()
        };
        assert!(fix_configuration(&mut input, false, |_, _| panic!()).is_err());
        assert!(fix_configuration(&mut input, true, |_, _| false).is_err());
        assert_eq!(input.config["provider"], "custom");
        assert_eq!(run_doctor(input, None).exit_code, 1);
    }

    #[test]
    fn offline_and_advisory_exit_codes() {
        let input = DoctorInput {
            config: json!({}),
            ..Default::default()
        };
        let outcome = run_doctor(input, None);
        assert_eq!(outcome.exit_code, 0);
        assert!(outcome
            .report
            .lines
            .iter()
            .any(|s| s.contains("Connectivity checks skipped")));
        assert_eq!(ack_advisory("unknown", &[], true, |_| panic!()), 2);
        assert_eq!(ack_advisory("id", &["id"], false, |_| panic!()), 1);
        assert_eq!(ack_advisory("id", &["id"], true, |_| true), 0);
    }
}
