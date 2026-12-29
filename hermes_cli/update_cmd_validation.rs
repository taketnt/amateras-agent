//! Parse the health report from a host-provided isolated runtime probe.
use serde_json::Value;
use std::time::Duration;

pub const CRITICAL_MODULES: [&str; 4] = ["hermes_cli.main", "run_agent", "model_tools", "toolsets"];
pub const TIMEOUT: Duration = Duration::from_secs(120);
pub type Failure = (String, String, String);

pub enum ProbeResult {
    Unavailable,
    TimedOut,
    Exited { code: i32, stdout: String },
}

fn error(kind: &str, detail: &str) -> Vec<Failure> {
    vec![("critical-module probe".into(), kind.into(), detail.into())]
}

pub fn critical_module_import_failures(result: ProbeResult, marker: &str) -> Vec<Failure> {
    let (code, output) = match result {
        ProbeResult::Unavailable => return Vec::new(),
        ProbeResult::TimedOut => {
            return error("TimeoutExpired", "timed out before reporting import health")
        }
        ProbeResult::Exited { code, stdout } => (code, stdout),
    };
    let malformed = || error("MalformedPayload", "reported malformed import health data");
    if marker.is_empty() {
        return malformed();
    }
    let Some((_, report)) = output.rsplit_once(marker) else {
        return error(
            "ProbeTerminated",
            &format!("terminated before reporting import health (exit code {code})"),
        );
    };
    let Ok(Value::Array(items)) = serde_json::from_str(report) else {
        return malformed();
    };
    let mut failures: Vec<Failure> = Vec::new();
    for row in items {
        let Some(fields) = row.as_array() else {
            return malformed();
        };
        let [Value::String(name), Value::String(kind), Value::String(detail)] = fields.as_slice()
        else {
            return malformed();
        };
        let failure = (name.clone(), kind.clone(), detail.clone());
        if let Some(previous) = failures.iter_mut().find(|item| &item.0 == name) {
            *previous = failure;
        } else {
            failures.push(failure);
        }
    }
    failures
}

pub fn validate_critical_modules_import(result: ProbeResult, marker: &str) -> Result<(), Failure> {
    match critical_module_import_failures(result, marker)
        .into_iter()
        .next()
    {
        Some(failure) => Err(failure),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_final_marker_is_authoritative() {
        let check = |text: &str| {
            validate_critical_modules_import(
                ProbeResult::Exited {
                    code: 0,
                    stdout: text.into(),
                },
                "@@",
            )
        };
        assert!(check("banner@@bad@@[]").is_ok());
        assert_eq!(check("@@[[1,2,3]]").unwrap_err().1, "MalformedPayload");
        assert_eq!(check("[]").unwrap_err().1, "ProbeTerminated");
        assert_eq!(
            check(r#"@@[["a","b","c"],["a","b","d"]]"#).unwrap_err().2,
            "d"
        );
    }
}
