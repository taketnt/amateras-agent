//! Ordered project checks. The host controls admission and process lifetime.
use serde_json::{json, Value};
use std::path::Path;

pub struct Phase {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub seconds: f64,
    pub output: String,
}

pub struct Options<'a> {
    pub phases: &'a [String],
    pub skip_start: bool,
    pub timeout: f64,
    pub ready_timeout: f64,
}

pub trait Host {
    fn compose_inactive(&self, root: &Path) -> bool;
    fn execute(
        &mut self,
        root: &Path,
        phase: &str,
        command: &str,
        timeout: f64,
    ) -> Result<Phase, String>;
    fn readiness(&mut self, root: &Path, recipe: &Value, timeout: f64) -> Result<Value, String>;
}

fn tail(text: &str) -> &str {
    text.char_indices()
        .rev()
        .nth(1999)
        .map_or(text, |(i, _)| &text[i..])
}

pub fn run_verify(
    root: &Path,
    recipe: &Value,
    opts: &Options<'_>,
    host: &mut impl Host,
) -> Result<Value, String> {
    if [opts.timeout, opts.ready_timeout]
        .iter()
        .any(|t| !t.is_finite() || *t <= 0.0)
        || opts
            .phases
            .iter()
            .any(|p| !matches!(p.as_str(), "bootstrap" | "build" | "test" | "start"))
    {
        return Err("invalid verification phase or timeout".into());
    }
    let selected = |key: &str| opts.phases.is_empty() || opts.phases.iter().any(|s| s == key);
    let start = selected("start") && !opts.skip_start && recipe["start"].is_string();
    if recipe["kind"] == "compose" && (selected("build") || start) && !host.compose_inactive(root) {
        return Err("cannot verify an active or unconfirmed Compose deployment".into());
    }
    let mut phases = Vec::new();
    let mut ok = true;
    'outer: for phase in ["bootstrap", "build", "test"] {
        if !selected(phase) {
            continue;
        }
        for command in recipe[phase].as_array().into_iter().flatten() {
            let command = command.as_str().ok_or("invalid command")?;
            let r = host.execute(root, phase, command, opts.timeout)?;
            ok = r.exit_code == Some(0) && !r.timed_out;
            phases.push(
                json!({"phase":phase,"command":command,"exitCode":r.exit_code,
                "duration":(r.seconds*1000.0).round()/1000.0,"outputTail":tail(&r.output),
                "timedOut":r.timed_out,"ok":ok}),
            );
            if !ok {
                break 'outer;
            }
        }
    }
    let mut ready = Value::Null;
    if ok && start {
        ready = host.readiness(root, recipe, opts.ready_timeout)?;
        ok = ready["ready"] == true;
    }
    if phases.is_empty() && ready.is_null() {
        return Err("no runnable phase selected".into());
    }
    Ok(json!({"recipe":recipe["name"],"ok":ok,"phases":phases,"readiness":ready}))
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct PhaseResult {
        phase: String,
        command: String,
        exit_code: Option<i64>,
        duration: f64,
        output_tail: String,
        timed_out: bool => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ReadinessResult {
        url: String,
        ready: bool,
        status_code: Option<i64>,
        duration: f64,
        error: Option<String> => null,
        output_tail: String => "",
    }
}

pub const DEFAULT_PHASE_TIMEOUT: f64 = 600.0;
pub const DEFAULT_READY_TIMEOUT: f64 = 60.0;
pub const TAIL_CHARS: usize = 2000;

crate::native::inputs::selectors! {
    @module membership;
    Selected {
        build ["build"],
        start ["start"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fail;
    impl Host for Fail {
        fn compose_inactive(&self, _: &Path) -> bool {
            false
        }
        fn execute(&mut self, _: &Path, p: &str, _: &str, _: f64) -> Result<Phase, String> {
            assert_eq!(p, "build");
            Ok(Phase {
                exit_code: None,
                timed_out: true,
                seconds: 1.0,
                output: "試".repeat(2500),
            })
        }
        fn readiness(&mut self, _: &Path, _: &Value, _: f64) -> Result<Value, String> {
            panic!()
        }
    }
    #[test]
    fn timeout_skips_later_phases_and_keeps_unicode_tail() {
        let r = run_verify(
            Path::new("."),
            &json!({"build":["b"],"test":["t"],"start":"s"}),
            &Options {
                phases: &[],
                skip_start: false,
                timeout: 1.0,
                ready_timeout: 1.0,
            },
            &mut Fail,
        )
        .unwrap();
        assert_eq!(r["ok"], false);
        assert_eq!(
            r["phases"][0]["outputTail"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            2000
        );
    }
}
