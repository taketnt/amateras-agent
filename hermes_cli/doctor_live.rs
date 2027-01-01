//! Optional live backend checks, with a separate host decision per target.
use super::doctor_connectivity::{Observation, ProbeHost};
use super::doctor_report::{Finding, Report};
use serde_json::Value;
use std::time::Duration;

pub const DEFAULT_PROBE_TIMEOUT: f64 = 10.0;

pub fn live_probe_timeout(config: &Value) -> Duration {
    let timeout = &config["doctor"]["live_probe_timeout"];
    let seconds = timeout
        .as_f64()
        .or_else(|| timeout.as_str()?.trim().parse().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(DEFAULT_PROBE_TIMEOUT)
        .max(1.0);
    Duration::try_from_secs_f64(seconds).unwrap_or(Duration::from_secs(10))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Pass,
    Warn,
    Fail,
    Skip,
}

pub fn classify_http(code: u16) -> Status {
    if (200..300).contains(&code) {
        Status::Pass
    } else {
        Status::Fail
    }
}

fn record(report: &mut Report, f: &mut Finding, name: &str, outcome: Observation) {
    use Observation::*;
    let (status, detail) = match outcome {
        Http(code) => {
            let hint = if matches!(code, 401 | 403) {
                " check local authentication"
            } else {
                ""
            };
            (classify_http(code), format!("HTTP {code}{hint}"))
        }
        Ready => (Status::Pass, String::new()),
        TimedOut => (Status::Fail, "timed out".into()),
        Unavailable => (Status::Fail, "backend unavailable".into()),
        NotConfigured if matches!(name, "TTS" | "STT") => {
            (Status::Warn, "missing configuration".into())
        }
        _ => (Status::Skip, "skipped".into()),
    };
    match status {
        Status::Pass => report.check_ok(name, &detail),
        Status::Warn => report.check_warn(name, &detail),
        Status::Fail => report.fail_and_issue(
            name,
            &detail,
            &format!("Live probe failed: {name} {detail}"),
            &mut f.manual_issues,
        ),
        Status::Skip => report.check_info(&format!("{name} skipped")),
    }
}

pub fn maybe_run_live_checks(
    report: &mut Report,
    config: &Value,
    live: bool,
    host: Option<&dyn ProbeHost>,
) -> Finding {
    let mut f = Finding::default();
    if !live {
        return f;
    }
    report.section("Live Backend Probes");
    let Some(host) = host else {
        report.check_info("No authorized probe host, skipped");
        return f;
    };
    let timeout = live_probe_timeout(config);
    let probe = |name: &str| {
        if host.approved(name) {
            host.probe(name, timeout)
        } else {
            Observation::NotAuthorized
        }
    };
    record(report, &mut f, "Browser", probe("browser"));
    let mut servers: Vec<_> = config["mcp_servers"]
        .as_object()
        .into_iter()
        .flatten()
        .collect();
    servers.sort_by(|a, b| a.0.cmp(b.0));
    if servers.is_empty() {
        report.check_info("MCP skipped, no servers configured");
    }
    for (name, row) in servers {
        if !row.is_object()
            || !crate::tools::mcp::policy::valid_identifier(name)
            || !crate::tools::mcp::models::mcp_server_enabled(row)
            || !super::mcp_security::validate_mcp_server_entry(name, row).is_empty()
        {
            report.check_info("MCP entry skipped");
            continue;
        }
        record(
            report,
            &mut f,
            &format!("MCP: {name}"),
            probe(&format!("mcp:{name}")),
        );
    }
    for (key, label) in [("tts", "TTS"), ("stt", "STT")] {
        let provider = config[key]["provider"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let result = if provider == "elevenlabs" {
            probe(&format!("{key}:{provider}"))
        } else {
            Observation::Unsupported
        };
        record(report, &mut f, label, result);
    }
    f
}

crate::hermes_cli::config::readers! {
    Config {
        doctor,
        mcp_servers,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ProbeResult {
        name: String,
        status: String,
        detail: String => "",
    }
}

pub fn matches_local_audio_providers(value: &str) -> bool {
    matches!(
        value,
        "" | "local" | "edge" | "neutts" | "kittentts" | "piper"
    )
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        doctor || {},
        mcp_servers || {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn http_and_timeout_boundaries() {
        assert_eq!(classify_http(299), Status::Pass);
        assert_eq!(classify_http(300), Status::Fail);
        assert_eq!(
            live_probe_timeout(&json!({"doctor":{"live_probe_timeout":"-2"}})),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn live_is_opt_in() {
        let mut r = Report::default();
        assert_eq!(
            maybe_run_live_checks(&mut r, &Value::Null, false, None),
            Finding::default()
        );
        assert!(r.lines.is_empty());
    }
}
