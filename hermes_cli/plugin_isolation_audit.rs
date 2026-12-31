//! Isolation readiness for local static source evidence. This never grants execution.
use super::{
    plugin_isolation::{unsupported_method, ISOLATION_HOST, ISOLATION_IN_PROCESS},
    plugins_load_guard::is_registrar,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const VERDICT_PORTABLE: &str = "portable";

pub struct IsolationReport {
    pub verdict: &'static str,
    pub reasons: Vec<String>,
    pub notes: Vec<String>,
    pub ctx_methods: BTreeSet<String>,
}

impl IsolationReport {
    pub fn host_ready(&self) -> bool {
        matches!(self.verdict, ISOLATION_HOST | VERDICT_PORTABLE)
    }
    pub fn summary(&self) -> String {
        match self.verdict {
            VERDICT_PORTABLE => "portable plugin".into(),
            ISOLATION_HOST => "compatible with the plugin host".into(),
            _ => format!("in-process only: {}", self.reasons.join("; ")),
        }
    }
    pub fn to_dict(&self) -> Value {
        json!({"verdict":self.verdict,"host_ready":self.host_ready(),"reasons":self.reasons,
            "notes":self.notes,"ctx_methods":self.ctx_methods})
    }
}

/// Names are resolved by a trusted static parser before submission, including aliases.
pub enum Action<'a> {
    Context(&'a str),
    Hook(&'a str),
    CoreWrite(&'a str),
    DirectCall(&'a str),
    CreateClient,
    Unparsed,
}

pub struct Site<'a> {
    pub file: &'a str,
    pub line: usize,
    pub action: Action<'a>,
}

fn runtime_file(file: &str) -> bool {
    let mut parts = file.rsplit('/');
    let name = parts.next().unwrap_or_default();
    !name.starts_with("test_")
        && name != "conftest.py"
        && !parts.any(|p| {
            p.starts_with('.')
                || matches!(
                    p,
                    "tests" | "test" | "__pycache__" | "node_modules" | "venv" | "docs"
                )
        })
}

pub fn audit_plugin_dir(
    manifest: &Value,
    has_python_entry: bool,
    sites: &[Site<'_>],
    complete: bool,
) -> IsolationReport {
    let mut report = IsolationReport {
        verdict: VERDICT_PORTABLE,
        reasons: vec![],
        notes: vec![],
        ctx_methods: BTreeSet::new(),
    };
    if !complete {
        report.reasons.push("incomplete source inventory".into());
    }
    if !has_python_entry && complete {
        return report;
    }
    let kind = manifest["kind"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if kind == "platform" {
        report.reasons.push("native gateway adapter".into());
    }
    for s in sites.iter().filter(|s| runtime_file(s.file)) {
        let at = format!("{}:{}", s.file, s.line);
        let reason = match &s.action {
            Action::Context(name) => {
                if is_registrar(name)
                    || matches!(*name, "dispatch_tool" | "inject_message" | "emit")
                {
                    report.ctx_methods.insert((*name).into());
                }
                if *name == "register_cli_command" {
                    report
                        .notes
                        .push("CLI command registration skipped by host".into());
                }
                unsupported_method(name).then(|| format!("local context required by {name}"))
            }
            Action::Hook(hook) => {
                report.ctx_methods.insert("register_hook".into());
                if *hook == "pre_gateway_dispatch" {
                    report
                        .notes
                        .push("gateway dispatch uses placeholder handles".into());
                }
                (*hook == "llm_http_response")
                    .then(|| "response headers stay in the process".into())
            }
            Action::CoreWrite(target) => Some(format!("changes a core attribute {target}")),
            Action::CreateClient if kind == "model-provider" => {
                Some("live client cannot cross the host boundary".into())
            }
            Action::DirectCall(target) => {
                let (module, method) = target.rsplit_once('.').unwrap_or_default();
                let direct = matches!(
                    *target,
                    "tools.registry.register"
                        | "tools.registry.deregister"
                        | "gateway.platform_registry.register"
                        | "providers.register_provider"
                ) || (module.ends_with("_registry")
                    && matches!(method, "register" | "register_provider"));
                (direct && !(kind == "model-provider" && *target == "providers.register_provider"))
                    .then(|| format!("direct registry call {target}"))
            }
            Action::Unparsed => Some("source could not be audited".into()),
            _ => None,
        };
        if let Some(reason) = reason {
            report.reasons.push(format!("{at} {reason}"));
        }
    }
    for rows in [&mut report.reasons, &mut report.notes] {
        let mut seen = BTreeSet::new();
        rows.retain(|s| seen.insert(s.clone()));
    }
    report.verdict = if report.reasons.is_empty() {
        ISOLATION_HOST
    } else {
        ISOLATION_IN_PROCESS
    };
    report
}

pub const ORDERED_STREAMING_MARKERS: &[&str] = &[
    "StreamingResponse",
    "EventSourceResponse",
    ".websocket(",
    "WebSocket",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_registration_is_data_only() {
        let sites = [Site {
            file: "provider.py",
            line: 1,
            action: Action::DirectCall("providers.register_provider"),
        }];
        assert!(
            audit_plugin_dir(&json!({"kind":"model-provider"}), true, &sites, true).host_ready()
        );
        assert!(!audit_plugin_dir(&json!({}), true, &sites, true).host_ready());
        assert!(!audit_plugin_dir(&json!({}), false, &[], false).host_ready());
    }
}
