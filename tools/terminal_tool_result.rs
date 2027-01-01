//! Model-facing results. The host must provide scrubbed output.
use crate::terminal_backends::environment::CommandResult;
use serde_json::{json, Value};

pub fn exit_code_meaning(command: &str, code: i32) -> Option<&'static str> {
    if code == 0 {
        return None;
    }
    let signal = if code < 0 {
        code.unsigned_abs()
    } else {
        code.saturating_sub(128) as u32
    };
    let note = match signal {
        3 => "SIGQUIT",
        4 => "SIGILL",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        9 => "SIGKILL (possible memory limit or forced termination)",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        15 => "SIGTERM",
        24 => "SIGXCPU",
        25 => "SIGXFSZ",
        _ => {
            if command.contains(['|', ';', '&', '\n']) {
                return None;
            }
            let base = command.split_whitespace().next()?.rsplit('/').next()?;
            match (base, code) {
                ("grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack", 1) => "No matches found",
                ("diff" | "colordiff", 1) => "Files differ",
                ("test" | "[", 1) => "Condition is false",
                ("find", 1) => "Some paths could not be accessed",
                ("curl", 6) => "Could not resolve host",
                ("curl", 7) => "Could not connect to host",
                ("curl", 22) => "HTTP response indicated an error",
                ("curl", 28) => "Operation timed out",
                ("git", 1) => "Non-zero Git status, which can indicate differences",
                _ => return None,
            }
        }
    };
    Some(note)
}
pub fn foreground(command: &str, result: CommandResult) -> Value {
    let mut out = json!({"output":result.output,"exit_code":result.returncode,"error":null});
    if result.interrupted {
        out["interrupted"] = json!(true)
    } else if result.timed_out {
        out["timed_out"] = json!(true)
    } else if let Some(note) = exit_code_meaning(command, result.returncode) {
        out["exit_code_meaning"] = json!(note)
    }
    if !result.interrupted && !result.timed_out {
        let note = if result.returncode == 0 {
            super::terminal_hints::annotate_masked_success(command, &result.output)
        } else {
            super::terminal_hints::annotate_failure(result.returncode, &result.output)
        };
        if let Some(note) = note {
            out["hint"] = json!(note)
        }
    }
    if let Some(status) = result.pipeline_status {
        if result.returncode == 0 && status.iter().any(|n| *n != 0) {
            out["warning"] = json!("An earlier pipeline stage returned a non-zero status")
        }
        out["pipeline_status"] = json!(status)
    }
    if let Some(path) = result.cwd {
        out["cwd"] = json!(path)
    }
    if let Some(cut) = result.cut {
        out["truncated"] = json!(true);
        out["omitted_chars"] = json!(cut.omitted);
        out["total_chars"] = json!(result.output_total_chars)
    }
    out
}
pub fn failure(reason: &str) -> Value {
    json!({"output":"","exit_code":null,"error":reason,"status":"failed"})
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        cut,
        cwd_fallback,
        environment_recreated,
        full_output_path,
        output => "",
        output_total_chars,
        pipeline_status,
        returncode => 0,
    }
}

crate::native::inputs::required! {
    Fallback {
        used,
    }
    Result {
        cut,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fallback {
        requested,
        used,
    }
}
