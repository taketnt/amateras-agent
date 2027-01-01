//! Opt-in connectivity checks. No endpoint, key, or raw transport error crosses this API.
use super::doctor_report::{Finding, Report};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    Http(u16),
    Ready,
    Unavailable,
    NotConfigured,
    TimedOut,
    NotAuthorized,
    Unsupported,
}

/// The host must bind authorization to the exact operation and active profile.
/// A probe must not trigger inference, installation, auth refresh, or retries.
pub trait ProbeHost: Sync {
    fn approved(&self, target: &str) -> bool;
    fn probe(&self, target: &str, timeout: Duration) -> Observation;
    fn healthy_oauth_fallback(&self, _target: &str) -> bool {
        false
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ProbeResult {
    pub target: &'static str,
    pub outcome: Observation,
}

pub fn bedrock_is_configured_provider(cfg: &Value) -> bool {
    let is_bedrock = |row: &Value| {
        row["provider"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("bedrock"))
    };
    is_bedrock(&cfg["model"])
        || ["fallback_providers", "fallback_model"].iter().any(|&k| {
            is_bedrock(&cfg[k])
                || cfg[k]
                    .as_array()
                    .is_some_and(|items| items.iter().any(is_bedrock))
        })
}

pub fn build_probes(cfg: &Value) -> Vec<&'static str> {
    let mut probes = vec!["ipv6", "openrouter", "anthropic"];
    if bedrock_is_configured_provider(cfg) {
        probes.push("bedrock");
    }
    probes.extend(["azure-foundry", "github"]);
    probes
}

pub fn run_probes(cfg: &Value, host: &dyn ProbeHost) -> Vec<ProbeResult> {
    std::thread::scope(|scope| {
        let tasks: Vec<_> = build_probes(cfg)
            .into_iter()
            .map(|target| {
                let task = host
                    .approved(target)
                    .then(|| scope.spawn(move || host.probe(target, Duration::from_secs(10))));
                (target, task)
            })
            .collect();
        tasks
            .into_iter()
            .map(|(target, task)| {
                let outcome = task.map_or(Observation::NotAuthorized, |t| {
                    t.join().unwrap_or(Observation::Unavailable)
                });
                ProbeResult { target, outcome }
            })
            .collect()
    })
}

pub fn check_api_connectivity(report: &mut Report, cfg: &Value, host: &dyn ProbeHost) -> Finding {
    use Observation::*;
    let mut f = Finding::default();
    for ProbeResult { target, outcome } in run_probes(cfg, host) {
        let label = match target {
            "ipv6" => "IPv6 route",
            "anthropic" => "Anthropic API",
            "openrouter" => "OpenRouter API",
            "bedrock" => "AWS Bedrock",
            "azure-foundry" => "Azure Foundry",
            _ => "GitHub token",
        };
        let issue = match outcome {
            Ready | Http(200) => {
                report.check_ok(label, "");
                continue;
            }
            NotAuthorized | Unsupported => {
                report.check_info(&format!("{label} skipped"));
                continue;
            }
            NotConfigured => {
                report.check_warn(label, "not configured");
                continue;
            }
            Http(401 | 403) => "review local authentication",
            Http(429) if target == "openrouter" => "rate limited",
            Http(402) if target == "openrouter" => "account unavailable",
            _ if matches!(target, "anthropic" | "ipv6") => {
                report.check_warn(label, "could not verify");
                continue;
            }
            TimedOut => "timed out",
            _ => "check network connectivity",
        };
        report.check_fail(label, issue);
        if !matches!(outcome, Http(401 | 403)) || !host.healthy_oauth_fallback(target) {
            f.issues.push(format!("{label}: {issue}"));
        }
    }
    f
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AWS_EC2_METADATA_DISABLED",
        InputType::Text,
        None,
    )]
};

crate::hermes_cli::config::readers! {
    Config {
        model,
    }
    ModelCfg {
        provider,
        entra,
    }
    Cfg {
        model,
    }
    EntraCfg {
        scope,
    }
}

crate::native::inputs::fields! {
    Body {
        error,
        type_field ["type"],
    }
    Kwargs {
        default_query,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        env_sources || [],
        hint,
        ok,
    }
}

pub const IPV6_PROBE_TIMEOUT: f64 = 2.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    EntraCfg {
        scope || "",
    }
    ModelCfg {
        entra || {},
        provider || "",
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        model,
    }
    Config {
        model,
    }
}

crate::native::inputs::checks! {
    Body {
        type_is_error ["type"] eq => "error",
    }
    Info {
        has_ok ["ok"] truthy,
    }
}

crate::native::inputs::normalized! {
    EntraCfg {
        scope_strip ["scope"] trim true true => "",
    }
    ModelCfg {
        provider_strip ["provider"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Deny;
    impl ProbeHost for Deny {
        fn approved(&self, _: &str) -> bool {
            false
        }
        fn probe(&self, _: &str, _: Duration) -> Observation {
            panic!("not permitted")
        }
    }

    #[test]
    fn no_approval_means_no_probe() {
        let results = run_probes(&Value::Null, &Deny);
        assert!(results
            .iter()
            .all(|r| r.outcome == Observation::NotAuthorized));
    }

    #[test]
    fn bedrock_requires_explicit_configuration() {
        assert!(!build_probes(&json!({})).contains(&"bedrock"));
        assert!(
            build_probes(&json!({"fallback_providers":[{"provider":"Bedrock"}]}))
                .contains(&"bedrock")
        );
    }
}
