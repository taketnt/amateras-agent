//! Generate the Slack app manifest locally. Socket Mode needs no public HTTP endpoint.
use crate::amateras_constants::get_amateras_home;
use serde_json::{json, Value};
use std::{env, fs, io::Write, path::PathBuf};

pub const SLACK_LONG_DESCRIPTION_MIN_CHARACTERS: usize = 175;
pub const SLACK_LONG_DESCRIPTION_MAX_CHARACTERS: usize = 4000;
const DESCRIPTION: &str = "Your Amateras agent on Slack";

#[derive(Debug, Default, PartialEq, Eq)]
pub enum WriteTarget {
    #[default]
    Stdout,
    DefaultFile,
    Path(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessagingExperience {
    #[default]
    Assistant,
    Agent,
    None,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ManifestOptions {
    pub name: Option<String>,
    pub description: Option<String>,
    pub long_description: Option<String>,
    pub long_description_file: Option<String>,
    pub slashes_only: bool,
    pub messaging_experience: MessagingExperience,
    pub write: WriteTarget,
}

pub fn build_full_manifest(
    name: &str,
    description: &str,
    messaging: MessagingExperience,
    long_description: Option<&str>,
    slashes: &[Value],
) -> Value {
    let mut features = json!({
        "app_home": {
            "home_tab_enabled":false,
            "messages_tab_enabled":true,
            "messages_tab_read_only_enabled":false
        },
        "bot_user":{"display_name":name.chars().take(80).collect::<String>(),"always_online":true},
        "slash_commands":slashes
    });
    let mut scopes = vec![
        "app_mentions:read",
        "channels:history",
        "channels:read",
        "chat:write",
        "commands",
        "files:read",
        "files:write",
        "groups:history",
        "groups:read",
        "im:history",
        "im:read",
        "im:write",
        "mpim:history",
        "mpim:read",
        "reactions:read",
        "users:read",
    ];
    let mut events = vec![
        "app_mention",
        "message.channels",
        "message.groups",
        "message.im",
        "message.mpim",
        "reaction_added",
        "reaction_removed",
    ];
    match messaging {
        MessagingExperience::Assistant => {
            features["assistant_view"] =
                json!({"assistant_description":"Chat with Amateras in threads and DMs."});
            scopes.push("assistant:write");
            events.extend([
                "assistant_thread_context_changed",
                "assistant_thread_started",
            ]);
        }
        MessagingExperience::Agent => {
            features["agent_view"] =
                json!({"agent_description":"Chat with Amateras in Slack Messages."});
            scopes.push("assistant:write");
            events.extend(["app_context_changed", "app_home_opened"]);
        }
        MessagingExperience::None => {}
    }
    scopes.sort_unstable();
    events.sort_unstable();
    let description = if description.is_empty() {
        DESCRIPTION
    } else {
        description
    };
    let mut display = json!({
        "name": name.chars().take(35).collect::<String>(),
        "description":description.chars().take(140).collect::<String>(),
        "background_color":"#1a1a2e"
    });
    if let Some(long) = long_description {
        display["long_description"] = json!(long);
    }
    json!({
        "_metadata":{"major_version":1,"minor_version":1},
        "display_information":display,
        "features":features,
        "oauth_config":{"scopes":{"bot":scopes}},
        "settings":{
            "event_subscriptions":{"bot_events":events},
            "interactivity":{"is_enabled":true},
            "org_deploy_enabled":false,
            "socket_mode_enabled":true,
            "token_rotation_enabled":false
        }
    })
}

fn expand_user(raw: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(raw);
    if let Ok(rest) = path.strip_prefix("~") {
        let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        return env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(rest))
            .ok_or_else(|| format!("set {key} to expand {raw}"));
    }
    Ok(path)
}

pub fn manifest(args: &ManifestOptions, slashes: &[Value]) -> Result<Value, String> {
    if args.slashes_only {
        if args.long_description.is_some() || args.long_description_file.is_some() {
            return Err("long description options cannot be used with --slashes-only".into());
        }
        return Ok(Value::Array(slashes.to_vec()));
    }
    let source;
    let long = match (&args.long_description, &args.long_description_file) {
        (Some(_), Some(_)) => return Err("choose one long description option".into()),
        (_, Some(path)) => {
            source = fs::read_to_string(expand_user(path)?)
                .map_err(|e| format!("cannot read long description from {path}: {e}"))?;
            Some(source.strip_prefix('\u{feff}').unwrap_or(&source))
        }
        (literal, _) => literal.as_deref(),
    };
    if let Some(value) = long {
        let n = value.chars().count();
        if n < SLACK_LONG_DESCRIPTION_MIN_CHARACTERS {
            return Err(format!("long description must be at least {SLACK_LONG_DESCRIPTION_MIN_CHARACTERS} characters (got {n})"));
        }
        if n > SLACK_LONG_DESCRIPTION_MAX_CHARACTERS {
            return Err(format!("long description must be at most {SLACK_LONG_DESCRIPTION_MAX_CHARACTERS} characters (got {n})"));
        }
    }
    Ok(build_full_manifest(
        args.name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Amateras"),
        args.description.as_deref().unwrap_or(DESCRIPTION),
        args.messaging_experience,
        long,
        slashes,
    ))
}

pub fn slack_manifest_command(
    args: &ManifestOptions,
    slashes: &[Value],
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> Result<(), String> {
    let mut payload =
        serde_json::to_string_pretty(&manifest(args, slashes)?).map_err(|e| e.to_string())?;
    payload.push('\n');
    let target = match &args.write {
        WriteTarget::Stdout => {
            return stdout
                .write_all(payload.as_bytes())
                .map_err(|e| e.to_string())
        }
        WriteTarget::DefaultFile => get_amateras_home()?.join("slack-manifest.json"),
        WriteTarget::Path(path) => expand_user(path)?,
    };
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    fs::write(&target, payload).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    writeln!(
        stderr,
        "Slack manifest written to: {}\n\n\
        Open https://api.slack.com/apps and select your Amateras app.\n\
        Paste the file into Features → App Manifest, save, and reinstall if prompted.\n\
        Enable Socket Mode and configure the bot (xoxb-) and app (xapp-) tokens.",
        target.display()
    )
    .map_err(|e| e.to_string())
}

crate::native::inputs::assign! {
    DisplayInformation {
        set_long_description ["long_description"],
    }
    Features {
        set_agent_view ["agent_view"],
        set_assistant_view ["assistant_view"],
    }
}
