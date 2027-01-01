use super::home_layout::{HomeLayout, ProfileState};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn normalize_profile_name(name: &str) -> Result<String, String> {
    let name = name.trim().to_lowercase();
    if name.is_empty() {
        return Err("profile name cannot be empty".into());
    }
    Ok(name)
}

pub fn valid_id(name: &str) -> bool {
    name.len() <= 64
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}

pub fn validate_profile_name(name: &str) -> Result<(), String> {
    if !valid_id(name) || matches!(name, "amateras" | "test" | "tmp" | "root" | "sudo") {
        return Err("invalid or reserved profile name".into());
    }
    Ok(())
}

pub fn get_profile_dir(root: &Path, name: &str) -> Result<PathBuf, String> {
    let id = normalize_profile_name(name)?;
    match id.as_str() {
        "default" => Ok(root.to_owned()),
        _ if valid_id(&id) => Ok(root.join("profiles").join(id)),
        _ => Err("invalid profile name".into()),
    }
}

pub fn profile_exists(root: &Path, name: &str) -> bool {
    HomeLayout::for_profile(root, name)
        .is_ok_and(|layout| layout.home() == root || layout.profile_state() == ProfileState::Live)
}

pub fn list_profile_names(root: &Path) -> io::Result<Vec<String>> {
    let mut names = vec![String::from("default")];
    let entries = match fs::read_dir(root.join("profiles")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(names),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string() {
            if name != "default" && valid_id(&name) && profile_exists(root, &name) {
                names.push(name);
            }
        }
    }
    names[1..].sort();
    Ok(names)
}

#[test]
fn resolves_only_single_components() {
    let root = Path::new("root");
    assert_eq!(get_profile_dir(root, " Default ").unwrap(), root);
    assert_eq!(
        get_profile_dir(root, " Ex-1 ").unwrap(),
        root.join("profiles/ex-1")
    );
    assert!(get_profile_dir(root, "../escape").is_err());
    assert!(!valid_id(&"x".repeat(65)));
    assert!(validate_profile_name("sudo").is_err());
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    ModelCfg {
        default,
        model,
        provider,
    }
    Cfg {
        gateway,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct ProfileInfo {
        name: String,
        path: std::path::PathBuf,
        is_default: bool,
        gateway_running: bool,
        model: Option<String> => null,
        provider: Option<String> => null,
        has_env: bool => false,
        skill_count: i64 => 0,
        alias_path: Option<std::path::PathBuf> => null,
        alias_name: Option<String> => null,
        distribution_name: Option<String> => null,
        distribution_version: Option<String> => null,
        distribution_source: Option<String> => null,
        description: String => "",
        description_auto: bool => false,
        display_name: String => "",
        bot_title: String => "",
        ui_meta: serde_json::Map<String, serde_json::Value> => {},
        previous_names: Vec<String> => [],
    }
}

pub const ORDERED_DEFAULT_EXPORT_INCLUDE_ROOT: &[&str] = &[
    "config.yaml",
    "SOUL.md",
    "MEMORY.md",
    "USER.md",
    "todo.json",
    "system_prompt.md",
    "AGENTS.md",
    "CLAUDE.md",
    ".cursorrules",
    "desktop.json",
    "skills",
    "cron",
    "scripts",
    "sessions",
    "plugins",
    "memories",
    "knowledge",
    "preferences",
];

pub const ORDERED_CLONE_ALL_STRIP: &[&str] = &[
    "gateway.pid",
    "gateway_state.json",
    "processes.json",
    "bot-desktop/launcher.pid",
    "bot-desktop/env",
    "bot-desktop/rfb.sock",
    "bot-desktop/lease.json",
    "bot-desktop/lease.lock",
    "bot-desktop/browser-profile/DevToolsActivePort",
    "bot-desktop/browser-profile/SingletonLock",
    "bot-desktop/browser-profile/SingletonCookie",
    "bot-desktop/browser-profile/SingletonSocket",
];

pub const ORDERED_CLONE_SUBDIR_FILES: &[&str] = &[
    "memories/MEMORY.md",
    "memories/USER.md",
    "cache/revoked-skills.json",
];

pub const ORDERED_CLONE_CONFIG_FILES: &[&str] = &["config.yaml", ".env", "SOUL.md"];

pub const ORDERED_CLONE_MATERIALIZE: &[&str] = &[".env", "config.yaml", "auth.json", "SOUL.md"];

pub const ORDERED_PROFILE_DIRS: &[&str] = &[
    "memories",
    "sessions",
    "skills",
    "skins",
    "logs",
    "plans",
    "workspace",
    "cron",
    "home",
];

crate::native::patterns::compiled!(
    STORE_COPY_PATTERN,
    r#"\A(?:auth\.json\..+|\.env\.bak.*|gateway-connections?(?:-tokens)?\.json\..+|\.proxy_token\..+\.tmp|config\.yaml\.(?:bak-\d{8}t\d{6}z(?:\.\d+)?|bak\.\d+|corrupt\..*|bak-pre-migrate-.*))\z"#
);

crate::native::patterns::compiled!(PYTHON_INTERPRETER_PATTERN, r#"^python[\d.]*w?(\.exe)?$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        description || "",
        description_auto => false,
        display_name || "",
        name,
        previous_names,
        source,
        start_time,
        ui_meta,
        version,
    }
    Info {
        cmdline || [],
        pid,
        username,
    }
}

pub const WRAPPER_READ_LIMIT: usize = 8192;
pub const SKILL_COUNT_TTL_SECONDS: f64 = 600.0;
pub const SKILL_COUNT_RECHECK_SECONDS: f64 = 60.0;

crate::native::inputs::required! {
    Cfg {
        gateway,
    }
    Data {
        pid,
    }
    Meta {
        previous_names,
        ui_meta,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Cfg {
        gateway ["gateway"],
        multiplex_profiles ["multiplex_profiles"],
    }
    Gateway {
        multiplex_profiles ["multiplex_profiles"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        gateway,
    }
    ModelCfg {
        default_field ["default"],
        model,
        provider,
    }
}

crate::native::inputs::edits! {
    Cfg {
        pop_gateway remove ["gateway"],
        pop_multiplex_profiles remove ["multiplex_profiles"] => null,
    }
    Existing {
        pop_display_name remove ["display_name"] => null,
        pop_previous_names remove ["previous_names"] => null,
    }
    Gateway {
        pop_multiplex_profiles remove ["multiplex_profiles"] => null,
    }
}

crate::native::inputs::assign! {
    Existing {
        set_description ["description"],
        set_description_auto ["description_auto"],
        set_display_name ["display_name"],
        set_previous_names ["previous_names"],
    }
    Meta {
        set_previous_names ["previous_names"],
        set_ui_meta ["ui_meta"],
    }
}

crate::native::inputs::normalized! {
    Bots {
        title_strip ["title"] trim true true => "",
    }
    Data {
        description_strip ["description"] trim true true => "",
        display_name_strip ["display_name"] trim true true => "",
    }
}
