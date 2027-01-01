//! Session launch and resume policy. No implicit gateway startup or prompt submission.
use super::gateway_chat_startup::Launch;
use super::gateway_chat_view::GatewayChatView;
use super::gateway_client::{GatewayClient, Transport};
use crate::agent::session_source::create_surface;
use serde_json::{json, Value};

fn provided(v: &Value) -> bool {
    !v.is_null() && v != false && v != ""
}

pub fn continue_title(args: &Value) -> Option<&str> {
    if provided(&args["resume"]) {
        None
    } else {
        args["continue_last"].as_str().filter(|s| !s.is_empty())
    }
}

pub fn wants_latest(args: &Value) -> bool {
    args["resume"]
        .as_str()
        .map_or(args["continue_last"] == true, |s| {
            s.trim().eq_ignore_ascii_case("latest")
        })
}

pub fn validate_options(args: &Value) -> Result<(), String> {
    for k in [
        "image",
        "worktree",
        "w",
        "no_restore_cwd",
        "run_budget",
        "verbose",
        "compact",
        "api_key",
        "base_url",
        "client_env",
        "yolo",
        "ignore_rules",
        "accept_hooks",
    ] {
        if provided(&args[k]) {
            return Err(format!("unsupported gateway launch option: {k}"));
        }
    }
    if args["create_if_missing"] == true && continue_title(args).is_none() {
        return Err("create-if-missing requires a title".into());
    }
    let flags = Launch {
        safe_mode: args["safe_mode"] == true,
        ignore_user_config: args["ignore_user_config"] == true,
        resume: provided(&args["resume"]) || provided(&args["continue_last"]),
        ..Launch::default()
    };
    if flags.bypass_launch() && !flags.resume && !provided(&args["model"]) {
        return Err("an explicit model is required without profile settings".into());
    }
    Ok(())
}

pub fn requested_policy(args: &Value) -> Value {
    let mut out = json!({});
    for k in [
        "model",
        "provider",
        "reasoning",
        "max_turns",
        "safe_mode",
        "ignore_user_config",
        "checkpoints",
        "pass_session_id",
    ] {
        if !args[k].is_null() && args[k] != false {
            out[k] = args[k].clone();
        }
    }
    for k in ["skills", "toolsets"] {
        if !provided(&args[k]) {
            continue;
        }
        let mut names = vec![];
        for v in args[k]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(&args[k]))
        {
            for name in v
                .as_str()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if k != "skills" || !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        if k == "toolsets" || !names.is_empty() {
            out[k] = json!(names);
        }
    }
    if let Some(source) = args["source"].as_str() {
        out["source"] = json!(create_surface(source));
    }
    out
}

pub fn check_resume_policy(
    args: &Value,
    snapshot: &Value,
    resolved_cwd: &str,
) -> Result<(), String> {
    let info = &snapshot["info"];
    let frozen = &info["launch_request"];
    let requested = requested_policy(args);
    for (k, v) in requested.as_object().unwrap() {
        if v != &frozen[k] && !(k == "model" && v == &frozen["model_requested"]) {
            return Err(format!("resume retains frozen session policy: {k} differs"));
        }
    }
    if provided(&args["in_dir"]) && info.get("cwd").unwrap_or(&frozen["cwd"]) != resolved_cwd {
        return Err("resume retains the frozen working directory".into());
    }
    Ok(())
}

pub fn run_gateway_chat<T: Transport>(
    c: &mut GatewayClient<T>,
    args: &Value,
    cwd: &str,
    workspace: Option<&str>,
    breadcrumb: Option<&str>,
    interactive_tty: bool,
) -> Result<GatewayChatView, String> {
    validate_options(args)?;
    let finite = provided(&args["oneshot"])
        || args["quiet"] == true
        || args["oneshot_exit"] == true
        || args["output_format"] == "stream-json"
        || (!interactive_tty && (provided(&args["q"]) || provided(&args["query"])));
    let title = continue_title(args);
    let create = args["create_if_missing"] == true;
    let resume = args["resume"].as_str().or(title);
    let snapshot = if wants_latest(args) {
        let mut found = None;
        if let Some(id) = breadcrumb.filter(|id| !id.is_empty() && args["continue_last"] == true) {
            match c.call("session.resume", json!({"session_id":id}), None) {
                Ok(s) => found = Some(s),
                Err(e) if e.reason() == "not_found" => {}
                Err(e) => return Err(e.reason().into()),
            }
        }
        match found {
            Some(s) => s,
            None => {
                let mut p = json!({"latest":"cli"});
                if let Some(w) = workspace {
                    p["workspace"] = json!(w);
                }
                c.call("session.resume", p, None)
                    .map_err(|e| e.reason().to_owned())?
            }
        }
    } else if let Some(name) = resume.filter(|s| !create && !s.is_empty()) {
        match c.call("session.resume", json!({"session_id":name}), None) {
            Ok(s) => s,
            Err(e) if e.reason() == "not_found" => c
                .call("session.resume", json!({"title":name}), None)
                .map_err(|e| e.reason().to_owned())?,
            Err(e) => return Err(e.reason().into()),
        }
    } else {
        let desc = c
            .call("runtime.describe", json!({}), None)
            .map_err(|e| e.reason().to_owned())?;
        let contract = &desc["session_create"];
        let accepts = |key: &str, name: &str| {
            contract[key]
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == name))
        };
        let mut params = requested_policy(args);
        let source = params
            .as_object_mut()
            .unwrap()
            .remove("source")
            .unwrap_or_else(|| {
                if finite && accepts("sources", "oneshot") {
                    json!("oneshot")
                } else {
                    json!("cli")
                }
            });
        if !accepts("sources", source.as_str().unwrap_or("")) {
            return Err("unsupported source".into());
        }
        if create {
            params["title"] = json!(title);
        }
        if accepts("parameters", "cwd") || provided(&args["in_dir"]) {
            params["cwd"] = json!(cwd);
        }
        for k in params.as_object().unwrap().keys() {
            if !accepts("parameters", k) {
                return Err(format!("unsupported creation parameter: {k}"));
            }
        }
        params["source"] = source;
        let id = c.transport.request_id();
        if id.is_empty() {
            return Err("missing request id".into());
        }
        params["request_id"] = json!(id);
        let s = c
            .call("session.create", params, None)
            .map_err(|e| e.reason().to_owned())?;
        return GatewayChatView::new(&s, finite);
    };
    check_resume_policy(args, &snapshot, cwd)?;
    GatewayChatView::new(&snapshot, finite)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        content,
        display_metadata,
        role,
    }
    Snapshot {
        messages => [],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Display {
        program_resume => true,
    }
    Policy {
        toolsets,
    }
}

crate::native::inputs::required! {
    Info {
        cwd,
    }
    Policy {
        skills,
        toolsets,
    }
    Requested {
        model,
    }
    Row {
        content,
        role,
    }
    Snapshot {
        stored_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Frozen {
        model_requested ["model_requested"],
    }
    Info {
        cwd ["cwd"],
    }
    Parameters {
        client_env ["client_env"],
        cwd ["cwd"],
    }
    Policy {
        skills ["skills"],
    }
    Requested {
        model ["model"],
    }
    Sources {
        oneshot ["oneshot"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Contract {
        parameters => [],
        sources => [],
    }
    Description {
        session_create => {},
    }
    Frozen {
        model,
        model_requested,
    }
}

crate::native::inputs::edits! {
    Policy {
        pop_skills remove ["skills"],
        pop_source remove ["source"] => null,
    }
}

crate::native::inputs::assign! {
    Frozen {
        set_cwd ["cwd"],
    }
    Policy {
        set_cwd ["cwd"],
        set_skills ["skills"],
        set_source ["source"],
        set_title ["title"],
        set_toolsets ["toolsets"],
    }
    Requested {
        set_cwd ["cwd"],
        set_model ["model"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_zero_and_launch_alias() {
        let args = json!({"model":"alias","max_turns":0,"skills":["a,b","b,c"]});
        let frozen = json!({"info":{"launch_request":{"model":"id","model_requested":"alias","max_turns":0,"skills":["a","b","c"]}}});
        assert!(check_resume_policy(&args, &frozen, "/").is_ok());
        assert!(check_resume_policy(&json!({"model":"other"}), &frozen, "/").is_err());
        assert!(!wants_latest(&json!({"continue_last":"latest"})));
        assert!(wants_latest(&json!({"resume":"Latest"})));
    }
}
