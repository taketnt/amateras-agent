//! Parse ACP startup requests without mutating environment or starting a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Version,
    Check,
    Setup,
    SetupBrowser { assume_yes: bool },
    Serve,
    Help,
}
pub fn parse_args(args: &[String]) -> Result<Action, String> {
    for arg in args {
        if !matches!(
            arg.as_str(),
            "--version"
                | "--check"
                | "--setup"
                | "--setup-browser"
                | "--yes"
                | "-y"
                | "-h"
                | "--help"
        ) {
            return Err("unknown amateras-acp option".into());
        }
    }
    let has = |s: &str| args.iter().any(|a| a == s);
    Ok(if has("--help") || has("-h") {
        Action::Help
    } else if has("--version") {
        Action::Version
    } else if has("--check") {
        Action::Check
    } else if has("--setup") {
        Action::Setup
    } else if has("--setup-browser") {
        Action::SetupBrowser {
            assume_yes: has("--yes") || has("-y"),
        }
    } else {
        Action::Serve
    })
}
pub fn should_log(message: &str, code: Option<i64>, method: Option<&str>) -> bool {
    !(message == "Background task failed"
        && code == Some(-32601)
        && matches!(method, Some("ping" | "health" | "healthcheck")))
}
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        method,
    }
}
