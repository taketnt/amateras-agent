//! Gateway command planning. Session identity and command permissions precede dispatch.
use super::{
    platform_registry::SUPPORTED,
    session_commands::{command_verdict, resolve_alias},
    session_setting_commands::session_busy_mode,
    slash_access::SlashAccessPolicy,
    slash_commands_branch_thread::parse_branch_args,
    slash_commands_goals::authorize_goal,
    slash_commands_session::parse_resume_args,
};
use crate::hermes_cli::commands::COMMAND_REGISTRY;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn supported(platform: &str) -> bool {
    platform != "api_server" && SUPPORTED.contains(&platform)
}
pub struct Access<'a> {
    pub source: &'a Value,
    pub user: &'a str,
    pub authenticated: bool,
    pub admin: bool,
    pub policy: &'a SlashAccessPolicy,
}
impl Access<'_> {
    pub fn permits(&self, name: &str) -> bool {
        self.permits_form(name, "")
    }
    fn permits_form(&self, name: &str, args: &str) -> bool {
        let platform = self.source["platform"].as_str().unwrap_or("");
        self.authenticated
            && !self.user.is_empty()
            && supported(platform)
            && self.source["is_bot"] != true
            && self.source["delivered_via_upstream_relay"] != true
            && (if name == "goal" {
                self.policy.can_run_form(self.user, name, args)
            } else {
                self.policy.can_run(self.user, name)
            })
            && !matches!(name, "login" | "billing" | "topup" | "yolo")
    }
    pub fn help(&self, gate: impl Fn(&str) -> bool) -> Vec<Value> {
        COMMAND_REGISTRY.iter().filter(|c|self.permits(c.name) && c.gateway_config_gate.is_none_or(&gate))
            .map(|c|json!({"name":c.name,"description":c.description,"args":c.args_hint,"aliases":c.aliases})).collect()
    }
    pub fn plan(
        &self,
        raw: &str,
        quick: &Value,
        gate: impl Fn(&str) -> bool,
    ) -> Result<Value, &'static str> {
        let raw = raw.trim().strip_prefix('/').ok_or("missing_prefix")?;
        let raw = if self.source["platform"] == "slack" {
            raw.strip_prefix("amateras ").unwrap_or(raw)
        } else {
            raw
        };
        let (name, args) = raw
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((raw, ""));
        let (name, args) = resolve_alias(name.to_ascii_lowercase(), args.trim().into(), quick)
            .map_err(|_| "invalid_command")?;
        let cmd = COMMAND_REGISTRY
            .iter()
            .find(|c| c.name == name)
            .ok_or("unknown_command")?;
        if !self.permits_form(&name, &args) || !cmd.gateway_config_gate.is_none_or(&gate) {
            return Err("permission_denied");
        }
        let mut intent = json!({"name":name,"args":args,"platform":self.source["platform"]});
        let arg = args.trim().to_ascii_lowercase();
        let verdict = command_verdict(&name, &args).map_err(|_| "invalid_args")?;
        intent["read_only"] = json!(verdict == "read");
        match name.as_str() {
            "goal" => authorize_goal(self.policy, self.user, &args, self.admin)?,
            "resume" => {
                let parsed = parse_resume_args(&args)?;
                if (parsed.cross_room || parsed.all) && !self.admin {
                    return Err("permission_denied");
                }
                intent["selection"] = json!({"all":parsed.all,"unnamed":parsed.unnamed,"cross_room":parsed.cross_room,
                    "target":parsed.target,"query":parsed.query});
            }
            "branch" => {
                let (here, title) = parse_branch_args(&args);
                intent["here"] = json!(here);
                intent["title"] = json!(title);
            }
            "help" => intent["commands"] = json!(self.help(gate)),
            "whoami" => intent["user_id"] = json!(self.user),
            "diff" => {
                intent["mode"] = json!(match arg.as_str() {
                    "" | "session" => "session",
                    "all" | "--all" | "head" => "all",
                    "staged" | "--staged" | "cached" | "--cached" => "staged",
                    _ => return Err("invalid_diff_mode"),
                })
            }
            "voice" => {
                intent["mode"] = json!(match arg.as_str() {
                    "on" | "enable" => "voice_only",
                    "off" | "disable" => "off",
                    "tts" => "all",
                    "" | "status" => "status",
                    _ => return Err("invalid_voice_mode"),
                })
            }
            "footer" => {
                intent["enabled"] = json!(match arg.as_str() {
                    "on" | "enable" | "true" | "1" => Some(true),
                    "off" | "disable" | "false" | "0" => Some(false),
                    "" | "status" => None,
                    _ => return Err("invalid_footer_mode"),
                })
            }
            "busy"
                if !matches!(
                    arg.as_str(),
                    "" | "status" | "queue" | "steer" | "interrupt"
                ) =>
            {
                return Err("invalid_busy_mode")
            }
            "restart" | "update" | "reload" | "rollback" if !self.admin => {
                return Err("permission_denied")
            }
            "restart" | "update" | "reload" | "rollback" | "new" | "undo" | "discard" => {
                intent["confirmation_required"] = json!(true)
            }
            "sethome" => intent["thread_id"] = json!(home_thread(self.source)),
            "bg" | "btw" if arg.is_empty() => return Err("missing_prompt"),
            _ => {}
        }
        Ok(intent)
    }
}
pub fn busy_status(live: &Value, policy: Option<&Value>, default: &str) -> Value {
    let mode = session_busy_mode(live, policy, default);
    json!({"mode":mode,"behavior":format!("gateway.busy.behavior_{mode}_short")})
}
pub fn home_thread(source: &Value) -> Option<&str> {
    let thread = source["thread_id"].as_str().filter(|s| !s.is_empty())?;
    if source["platform"] == "slack" && source["message_id"] == thread {
        return None;
    }
    Some(thread)
}
pub fn restart_notify_payload(event: &Value) -> Option<Value> {
    let source = &event["source"];
    if !supported(source["platform"].as_str()?) || source["delivered_via_upstream_relay"] == true {
        return None;
    }
    let mut data = json!({"platform":source["platform"],"chat_id":source["chat_id"],"chat_type":source["chat_type"]});
    for (k, v) in [
        ("thread_id", &source["thread_id"]),
        ("message_id", &event["message_id"]),
        ("profile", &source["profile"]),
    ] {
        if !v.is_null() && v != "" {
            data[k] = v.clone();
        }
    }
    Some(data)
}
/// Only a selection. The approval gate must still validate the exact requester and pending request IDs.
pub fn approval_selection(raw: &str, job_count: usize) -> Result<Value, &'static str> {
    let mut nums = BTreeSet::new();
    let (mut jobs, mut command, mut all) = (false, false, false);
    let mut choice = "once";
    for token in raw.to_ascii_lowercase().split_whitespace() {
        match token {
            "always" | "permanent" | "permanently" => choice = "always",
            "session" | "ses" => {
                if choice != "always" {
                    choice = "session";
                }
            }
            "once" => {}
            "all" => all = true,
            "command" => command = true,
            "jobs" => jobs = true,
            _ => {
                jobs = true;
                for n in token.strip_suffix(',').unwrap_or(token).split(',') {
                    let n = n.parse::<usize>().map_err(|_| "invalid_job")?;
                    if n == 0 || n > job_count {
                        return Err("invalid_job");
                    }
                    nums.insert(n);
                }
            }
        }
    }
    if jobs && command || all && !nums.is_empty() {
        return Err("ambiguous_card");
    }
    if jobs && job_count == 0 {
        return Err("no_pending_jobs");
    }
    Ok(
        json!({"choice":choice,"all":all,"target":if jobs{Some("jobs")}else if command{Some("command")}else{None},"indices":nums}),
    )
}
pub fn fenced_truncated_diff(diff: &str) -> String {
    let total = diff.lines().count();
    let short = diff.lines().take(60).collect::<Vec<_>>().join("\n");
    let note = if total > 60 || short.chars().count() > 3000 {
        format!("\n… ({total} lines)")
    } else {
        String::new()
    };
    let fence = "\u{60}".repeat(3);
    format!(
        "{fence}diff\n{}{note}\n{fence}",
        short.chars().take(3000).collect::<String>()
    )
}

crate::hermes_cli::config::readers! {
    LoadConfig {
        kanban_auto_subscribe_on_create ["kanban", "auto_subscribe_on_create"] => true,
    }
    UserConfig {
        display_tool_progress_command ["display", "tool_progress_command"],
    }
}

crate::native::patterns::compiled!(JOB_NUMBERS_PATTERN, r#"\A(?:\d+(?:,\d+)*,?)\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        attempts => 0,
        description,
        pause_reason,
        paused,
        skills => [],
    }
    Item {
        description => "",
        name => "",
    }
    Job {
        index => 0,
        name || "",
    }
    Result {
        added => [],
        diff => "",
        empty,
        error,
        removed => [],
        stat => "",
        success,
        total => 0,
        untracked => [],
    }
}

crate::native::inputs::required! {
    Cp {
        checkpoints_enabled,
    }
    Effective {
        enabled,
    }
    Info {
        channel_name,
        member_count,
        members,
        slug,
    }
    Pending {
        confirm_id,
    }
    Result {
        error,
        reason,
        restored_to,
        success,
    }
    Sub {
        chat_id,
        platform,
        thread_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        all ["all"],
    }
    Choices {
        always ["always"],
        session ["session"],
    }
    Every {
        default_field ["default"],
    }
    Words {
        local ["local"],
        upload ["upload"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Card {
        jobs,
        kind || "command",
    }
    Job {
        index_field ["index"] => 0,
    }
    Pending {
        command,
    }
}

crate::native::inputs::assign! {
    Data {
        set_delivered_via_upstream_relay ["delivered_via_upstream_relay"] => true,
        set_transport_profile ["transport_profile"],
        set_update_id ["update_id"],
    }
}

crate::native::inputs::checks! {
    Info {
        has_paused ["paused"] truthy,
    }
    Pending {
        command_is_reload_mcp ["command"] eq => "reload mcp",
    }
    Result {
        has_empty ["empty"] truthy,
        has_success ["success"] truthy,
    }
}
