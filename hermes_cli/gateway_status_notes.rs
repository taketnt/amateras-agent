//! Diagnostics consume public gateway facts. Discovery and redaction belong to the host.
use crate::gateway::stream_consumer_redact::redact_to_fixpoint;
use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

#[derive(Default)]
pub struct GatewayRuntimeSnapshot {
    pub manager: String,
    pub service_installed: bool,
    pub service_running: bool,
    pub gateway_pids: Vec<u32>,
    pub service_scope: Option<String>,
}

pub fn gateway_manager_label(snapshot: &GatewayRuntimeSnapshot) -> &str {
    if !snapshot.gateway_pids.is_empty()
        && !snapshot.service_running
        && (snapshot.service_installed || snapshot.service_scope.is_some())
    {
        "manual"
    } else {
        &snapshot.manager
    }
}

pub struct Observation {
    pub state: String,
    pub reason_code: String,
}

pub fn incompatible_owner_verdict(
    home: &Path,
    discover: impl FnOnce(&Path, Duration) -> Option<Observation>,
) -> Option<String> {
    let observed = discover(home, Duration::from_millis(1500))?;
    if observed.state != "incompatible" {
        return None;
    }
    let reason = if observed.reason_code.is_empty() {
        "unknown"
    } else {
        observed.reason_code.as_str()
    };
    Some(format!("incompatible: {reason}"))
}

pub fn report_incompatible_owner(
    pids: &[u32],
    verdict: Option<&str>,
    output: &mut dyn Write,
) -> io::Result<bool> {
    let Some(reason) = verdict.filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    let running = if pids.is_empty() {
        "The running gateway".to_owned()
    } else {
        let ids = pids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        format!("Gateway is running (PID: {ids})")
    };
    writeln!(
        output,
        "✗ {running} but cannot serve this Amateras ({reason})"
    )?;
    writeln!(
        output,
        "  Another Amateras version started it. TUI, Desktop and chat cannot attach."
    )?;
    writeln!(output, "  Replace it with this version")?;
    writeln!(output, "    amateras gateway restart")?;
    Ok(true)
}

pub fn print_standalone_by_config(
    active: Option<&str>,
    roster: &[String],
    served: &[String],
    output: &mut dyn Write,
) -> io::Result<()> {
    if active.is_some_and(|s| !s.is_empty() && s != "default") {
        return Ok(());
    }
    let names: BTreeSet<_> = roster
        .iter()
        .filter(|n| n.as_str() != "default" && !served.contains(*n))
        .map(String::as_str)
        .collect();
    if !names.is_empty() {
        let list = names.into_iter().collect::<Vec<_>>().join(", ");
        writeln!(
            output,
            "standalone by config (temporary compatibility shim): {list}"
        )?;
    }
    Ok(())
}

/// A failed redaction never falls back to the captured process arguments.
pub fn print_scrubbed_output(
    stdout: &str,
    stderr: &str,
    redact: &dyn Fn(&str) -> Option<String>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<()> {
    let scrub = |s: &str| redact(s).unwrap_or_else(|| "[REDACTED]".to_owned());
    if !stdout.is_empty() {
        out.write_all(redact_to_fixpoint(stdout, &scrub).as_bytes())?;
    }
    if !stderr.is_empty() {
        err.write_all(redact_to_fixpoint(stderr, &scrub).as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_mismatch_and_manual_environment() {
        let mut s = GatewayRuntimeSnapshot {
            manager: "docker".into(),
            gateway_pids: vec![10],
            ..Default::default()
        };
        assert_eq!(gateway_manager_label(&s), "docker");
        s.service_scope = Some("user".into());
        assert_eq!(gateway_manager_label(&s), "manual");
        s.service_running = true;
        assert_eq!(gateway_manager_label(&s), "docker");
    }

    #[test]
    fn output_is_separate_and_scrubbed() {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let scrub = |s: &str| (s != "sensitive").then(|| s.to_string());
        print_scrubbed_output("ok\n", "sensitive", &scrub, &mut out, &mut err).unwrap();
        assert_eq!(out, b"ok\n");
        assert_eq!(err, b"[REDACTED]");
    }

    #[test]
    fn incompatible_peer_has_actionable_recovery() {
        let reason = incompatible_owner_verdict(Path::new("home"), |_, timeout| {
            assert_eq!(timeout, Duration::from_millis(1500));
            Some(Observation {
                state: "incompatible".into(),
                reason_code: String::new(),
            })
        });
        let mut out = Vec::new();
        assert!(report_incompatible_owner(&[3, 5], reason.as_deref(), &mut out).unwrap());
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("PID: 3, 5"));
        assert!(s.contains("incompatible: unknown"));
        assert!(s.contains("amateras gateway restart"));
    }
}
