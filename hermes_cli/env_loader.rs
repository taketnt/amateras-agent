//! Read-only dotenv layers. Every lookup is an explicit owner-scoped snapshot.
use super::{
    config_env_refs::Environment,
    config_env_routing::valid_name,
    config_secret_refs::is_sensitive_key,
    dotenv_parser::{decode_dotenv_bytes, parse_dotenv_bindings_text, resolve_dotenv_assignments},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

pub fn cleaned_credential(key: &str, value: &str) -> String {
    if ["_API_KEY", "_TOKEN", "_SECRET", "_KEY"]
        .iter()
        .any(|s| key.ends_with(*s))
    {
        value.chars().filter(char::is_ascii).collect()
    } else {
        value.to_owned()
    }
}

pub fn dotenv_text_for_load(raw: &[u8]) -> Result<String, String> {
    if raw.starts_with(&[255, 254, 0, 0]) || raw.starts_with(&[0, 0, 254, 255]) {
        return Err("unsupported dotenv encoding".into());
    }
    let utf16 = raw.starts_with(&[255, 254]) || raw.starts_with(&[254, 255]);
    if utf16 && raw.len() % 2 != 0 {
        return Err("truncated UTF-16 dotenv".into());
    }
    Ok(decode_dotenv_bytes(raw, true, true)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

fn read(path: &Path) -> Result<String, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Ok(meta) if meta.is_file() && meta.len() <= 4 * 1024 * 1024 => {
            dotenv_text_for_load(&fs::read(path).map_err(|_| "cannot read dotenv")?)
        }
        _ => Err("unsafe or unreadable dotenv".into()),
    }
}

fn layer(
    text: &str,
    lookup: &Environment,
    allowed: &BTreeSet<String>,
    override_env: bool,
) -> Result<Environment, String> {
    let mut entries = Vec::new();
    let public: Environment = lookup
        .iter()
        .filter(|(k, _)| allowed.contains(*k) && !is_sensitive_key(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut secrets = Environment::new();
    for binding in parse_dotenv_bindings_text(text) {
        if binding.error {
            return Err("invalid dotenv assignment".into());
        }
        let Some((name, value)) = binding.assignment else {
            continue;
        };
        if !valid_name(&name) || !allowed.contains(&name) || name == "AMATERAS_HOME" {
            continue;
        }
        if is_sensitive_key(&name) {
            if let Some(raw) = value {
                if raw.contains("${") {
                    return Err("credential interpolation is disabled".into());
                }
                secrets.insert(name.clone(), cleaned_credential(&name, &raw));
            }
        } else {
            entries.push((name, value));
        }
    }
    let resolved = resolve_dotenv_assignments(&entries, &public, override_env, None, |_| false);
    let mut selected: Environment = resolved
        .into_iter()
        .filter_map(|(k, v)| v.map(|s| (k, s)))
        .collect();
    selected.extend(secrets);
    Ok(selected)
}

#[derive(Default)]
pub struct Layers {
    pub own: Environment,
    pub managed: Environment,
}

impl Layers {
    pub fn resolve(&self, key: &str) -> Option<&str> {
        self.managed
            .get(key)
            .or_else(|| self.own.get(key))
            .map(String::as_str)
    }

    pub fn has_nonblank_dotenv_value(&self, key: &str) -> bool {
        self.resolve(key).is_some_and(|v| !v.trim().is_empty())
    }

    pub fn env_provenance(&self) -> BTreeMap<&'static str, Vec<String>> {
        BTreeMap::from([
            ("dotenv", self.own.keys().cloned().collect()),
            ("managed", self.managed.keys().cloned().collect()),
        ])
    }
}

pub fn resolve_home_dotenv_layers(
    home: &Path,
    managed: Option<&Path>,
    lookup: &Environment,
    allowed: &BTreeSet<String>,
) -> Result<Layers, String> {
    let own = layer(&read(&home.join(".env"))?, lookup, allowed, true)?;
    let mut scope = lookup.clone();
    scope.extend(own.clone());
    let managed = match managed {
        Some(dir) => layer(&read(&dir.join(".env"))?, &scope, allowed, true)?,
        None => Environment::new(),
    };
    Ok(Layers { own, managed })
}

pub fn resolve_project_dotenv(
    path: &Path,
    lookup: &Environment,
    allowed: &BTreeSet<String>,
) -> Result<Environment, String> {
    let safe = allowed
        .iter()
        .filter(|k| !is_sensitive_key(k))
        .cloned()
        .collect();
    let mut result = layer(&read(path)?, lookup, &safe, false)?;
    result.retain(|key, _| !lookup.contains_key(key));
    Ok(result)
}

/// Return a staged edit for the authorized owner, preserving unrelated raw lines.
pub fn remove_whole_dotenv_assignments(raw: &str, key: &str) -> Result<Option<String>, String> {
    if !valid_name(key) {
        return Err("invalid environment name".into());
    }
    let mut out = String::new();
    let mut removed = false;
    for binding in parse_dotenv_bindings_text(raw) {
        if binding.error {
            return Err("invalid dotenv assignment".into());
        }
        if binding
            .assignment
            .as_ref()
            .is_some_and(|(name, _)| name == key)
        {
            removed = true;
        } else {
            out.push_str(binding.original);
        }
    }
    Ok(removed.then_some(out))
}

/// Inputs are scoped to their consumer. In particular, a name may have
/// different numeric defaults in two parts of the application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputType {
    Text,
    Integer,
    Number,
    Flag,
}

#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub name: &'static str,
    pub kind: InputType,
    pub numeric_default: Option<&'static str>,
}
impl Input {
    pub const fn new(
        name: &'static str,
        kind: InputType,
        numeric_default: Option<&'static str>,
    ) -> Self {
        Self {
            name,
            kind,
            numeric_default,
        }
    }
    pub fn valid(&self, raw: &str) -> bool {
        let s = raw.trim();
        match self.kind {
            InputType::Integer => s.parse::<i64>().is_ok(),
            InputType::Number => s.parse::<f64>().is_ok_and(f64::is_finite),
            InputType::Flag => crate::utils::booleans::parse_bool_token(s).is_some(),
            InputType::Text => !raw.contains('\0'),
        }
    }
}
pub struct Consumer {
    pub module: &'static str,
    pub inputs: &'static [Input],
}
impl Consumer {
    /// Resolve only declared names and leave policy decisions to the consumer.
    /// Invalid explicit values never silently turn into defaults.
    pub fn settings<'a>(
        &self,
        process: &'a Environment,
        layers: &'a Layers,
    ) -> Result<BTreeMap<&'static str, &'a str>, &'static str> {
        let mut result = BTreeMap::new();
        for input in self.inputs {
            if let Some(value) = layers
                .resolve(input.name)
                .or_else(|| process.get(input.name).map(String::as_str))
                .or(input.numeric_default)
            {
                if !input.valid(value) {
                    return Err(input.name);
                }
                result.insert(input.name, value);
            }
        }
        Ok(result)
    }
}
// Keep the public filter name and the selected module in sync.
macro_rules! consumers {
    ($($root:ident $(:: $part:ident)*),+ $(,)?) => {
        &[$(Consumer {
            module: concat!(stringify!($root), $("/", stringify!($part)),*),
            inputs: crate::$root $(::$part)* ::ENV_INPUTS,
        }),+]
    };
}
pub const CONSUMERS: &[Consumer] = consumers![
    acp_adapter::gateway_server,
    agent::activity_tracking,
    agent::anthropic_credentials,
    agent::api_request_hooks,
    agent::auxiliary_client,
    agent::background_review,
    agent::bedrock_adapter,
    agent::chat_completion_helpers,
    agent::chat_completion_local,
    agent::checkpoints::manager,
    agent::credential_pool::pool,
    agent::delegation_context,
    agent::file_safety,
    agent::i18n,
    agent::kanban_stop,
    agent::kanban_turn_recovery,
    agent::lsp::servers,
    agent::lsp::workspace,
    agent::monitoring::gateway_health_export,
    agent::prompt_builder,
    agent::redact,
    agent::runtime_cwd,
    agent::skill_bundles,
    agent::skill_commands,
    agent::skill_utils,
    agent::system_prompt,
    agent::transports::codex_app_server,
    agent::transports::codex_app_server_session,
    agent::turn_finalizer,
    agent::turn_iteration_prep,
    agent::turn_stop_gates,
    amateras_constants,
    approval::detection::home_fold,
    approval::gate,
    approval::human_input_hooks,
    approval::write_approval,
    browser::lightpanda,
    browser::session,
    cron::env_settings,
    cron::jobs,
    cron::scheduler,
    cron::scheduler_bookkeeping,
    cron::scheduler_delivery,
    gateway::config,
    gateway::config_env,
    gateway::config_loader,
    gateway::control_socket,
    gateway::dependency_generation_exit,
    gateway::hosted_room_peer,
    gateway::kanban_watchers,
    gateway::lifecycle_ledger,
    gateway::platforms::api_server,
    gateway::platforms::base,
    gateway::platforms::base_kanban_media,
    gateway::platforms::base_log_safety,
    gateway::platforms::docker_media_paths,
    gateway::relay::__init__,
    gateway::relay::link,
    gateway::relay::ws_transport,
    gateway::restart_launch,
    gateway::run,
    gateway::run_bootstrap,
    gateway::run_busy,
    gateway::run_config_loaders,
    gateway::run_startup,
    gateway::run_turn,
    gateway::run_turn_runner,
    gateway::run_turn_setup_guard,
    gateway::runtime_footer,
    gateway::session,
    gateway::session_context,
    gateway::session_lifecycle,
    gateway::session_local_inventory,
    gateway::shutdown_forensics,
    gateway::shutdown_watchdog,
    gateway::slash_commands_status,
    gateway::status,
    gateway::systemd_notify,
    gateway::systemd_scope,
    gateway::systemd_stop_mark,
    hermes_cli::_install_repair,
    hermes_cli::_launchers,
    hermes_cli::_old_updater,
    hermes_cli::approvals_test,
    hermes_cli::bang_shell,
    hermes_cli::cli_inline_images,
    hermes_cli::cli_session_mixin,
    hermes_cli::cli_single_query,
    hermes_cli::cli_undo_hint,
    hermes_cli::codex_models,
    hermes_cli::config,
    hermes_cli::config_backend,
    hermes_cli::doctor_config,
    hermes_cli::doctor_connectivity,
    hermes_cli::doctor_platform,
    hermes_cli::doctor_state,
    hermes_cli::doctor_tools,
    hermes_cli::dump,
    hermes_cli::env_loader,
    hermes_cli::gateway_launchd,
    hermes_cli::gateway_ld_library_path,
    hermes_cli::gateway_migrate,
    hermes_cli::gateway_migrate_backends_windows,
    hermes_cli::gateway_rollback,
    hermes_cli::gateway_runtime_cli,
    hermes_cli::gateway_service_owner,
    hermes_cli::gateway_service_writes,
    hermes_cli::gateway_session_store,
    hermes_cli::install_state,
    hermes_cli::kanban,
    hermes_cli::kanban_db,
    hermes_cli::kanban_db_connect,
    hermes_cli::kanban_db_context,
    hermes_cli::kanban_db_dispatch,
    hermes_cli::kanban_db_respawn_guard,
    hermes_cli::kanban_db_workspace,
    hermes_cli::kanban_specify,
    hermes_cli::kanban_worker_client,
    hermes_cli::main,
    hermes_cli::main_resume_args,
    hermes_cli::plugin_host_child,
    hermes_cli::plugin_identity,
    hermes_cli::plugin_validate,
    hermes_cli::plugins_cmd,
    hermes_cli::plugins_context,
    hermes_cli::process_identity,
    hermes_cli::profiles,
    hermes_cli::quiet_single_query,
    hermes_cli::runtime_provider_custom,
    hermes_cli::setup_terminal,
    hermes_cli::single_query_steer,
    hermes_cli::source_build,
    hermes_cli::source_check,
    hermes_cli::status,
    hermes_cli::stdio,
    hermes_cli::subcommands::computer_use,
    hermes_cli::terminal_notify,
    hermes_cli::tools_config_cua,
    hermes_cli::update_cancel_gate,
    hermes_cli::update_cmd,
    hermes_cli::update_cmd_fleet,
    hermes_cli::update_cmd_maint,
    hermes_cli::update_cmd_posix_pause,
    hermes_cli::update_cmd_stale_survivors,
    hermes_cli::update_launch_files,
    hermes_cli::update_lock,
    hermes_cli::update_pause_record,
    hermes_cli::update_receipt,
    hermes_cli::update_restart_recovery,
    hermes_cli::verify_cmd,
    hermes_cli::web_routers::audio,
    hermes_cli::web_routers::files,
    hermes_cli::web_routers::messaging,
    hermes_cli::web_routers::oauth,
    hermes_cli::web_routers::status,
    hermes_cli::web_server,
    hermes_cli::web_server_files,
    hermes_cli::web_server_gateway,
    hermes_cli::web_server_lifecycle,
    hermes_cli::web_server_messaging,
    hermes_platform::host::runtime,
    hermes_platform::resolver::core,
    hermes_platform::resolver::git,
    hermes_platform::resolver::windows_package,
    persistence::sqlite::_state::guard,
    plugins::platforms::a2a::adapter,
    plugins::platforms::a2a::protocol,
    plugins::platforms::google_chat::adapter,
    plugins::platforms::slack::gateway_env,
    run_agent,
    terminal_backends::docker,
    terminal_backends::environment,
    terminal_backends::local,
    terminal_backends::local_env_policy,
    terminal_backends::process_registry_wait,
    terminal_backends::ssh,
    terminal_backends::sudo,
    terminal_backends::workspace_paths,
    tools::browser_use_cli,
    tools::builtin::files::operations,
    tools::builtin::files::state,
    tools::code_execution_tool,
    tools::connectors::mcp_oauth,
    tools::cronjob_tools,
    tools::image_generation_tool,
    tools::mcp::auth::flows,
    tools::mcp::transport,
    tools::schemas,
    tools::skills_tool,
    tools::terminal_tool,
    tools::toolsets,
    utils::url_safety,
];

/// No raw values or unrecognized variable names are ever returned.
pub fn inspect_inputs(
    process: &Environment,
    layers: &Layers,
    filter: Option<&str>,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let mut rows = Vec::new();
    for consumer in CONSUMERS {
        if filter.is_some_and(|s| {
            s != consumer.module
                && !consumer
                    .module
                    .strip_prefix(s)
                    .is_some_and(|suffix| suffix.starts_with('/'))
        }) {
            continue;
        }
        for input in consumer.inputs {
            let name = input.name;
            let process_value = process.get(name);
            let dotenv = layers.own.contains_key(name);
            let managed = layers.managed.contains_key(name);
            let source = if managed {
                "managed"
            } else if dotenv {
                "dotenv"
            } else if process_value.is_some() {
                "process"
            } else if input.numeric_default.is_some() {
                "default"
            } else {
                "unset"
            };
            let effective = layers
                .resolve(name)
                .or_else(|| process_value.map(String::as_str));
            let state = match effective {
                None => "absent",
                Some(s) if s.trim().is_empty() => "blank",
                Some(s) if !input.valid(s) => "invalid",
                _ => "set",
            };
            rows.push(json!({
            "module":consumer.module,"name":name,"source":source,"state":state,
            "type":format!("{:?}",input.kind).to_lowercase(),
            "shadowed":(managed&&dotenv)||((managed||dotenv)&&process_value.is_some()),
            "numeric_default":input.numeric_default,
            }));
        }
    }
    if rows.is_empty() {
        return Err("unknown environment module".into());
    }
    Ok(json!(rows))
}
pub fn environment_report(home: &Path, filter: Option<&str>) -> Result<String, String> {
    let allowed: BTreeSet<String> = CONSUMERS
        .iter()
        .flat_map(|c| c.inputs)
        .map(|i| i.name.to_owned())
        .collect();
    let mut process = Environment::new();
    for name in &allowed {
        if let Some(value) = std::env::var_os(name) {
            process.insert(
                name.clone(),
                value
                    .into_string()
                    .map_err(|_| "invalid environment encoding")?,
            );
        }
    }
    let layers = resolve_home_dotenv_layers(home, None, &process, &allowed)?;
    serde_json::to_string_pretty(&inspect_inputs(&process, &layers, filter)?)
        .map_err(|_| "cannot render environment report".into())
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "OP_SERVICE_ACCOUNT_TOKEN",
        InputType::Text,
        None,
    )]
};

crate::native::failure::named! {
    DotenvNotUtf8: ["OSError", "Exception"],
}

pub const STALE_RETRIES: usize = 3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_credential_expansion() {
        let allowed = BTreeSet::from(["LOCAL_TOKEN".into(), "NAME".into()]);
        let result = layer(
            "LOCAL_TOKEN=private\nNAME=${LOCAL_TOKEN}\n",
            &Environment::new(),
            &allowed,
            true,
        )
        .unwrap();
        assert_eq!(result["LOCAL_TOKEN"], "private");
        assert_ne!(result["NAME"], "private");
    }

    #[test]
    fn whole_assignment_removal() {
        let output = remove_whole_dotenv_assignments("A='one\ntwo'\nB=kept\nA=again\n", "A")
            .unwrap()
            .unwrap();
        assert_eq!(output.trim(), "B=kept");
    }
}
