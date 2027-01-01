//! Profile-bound snapshots and idempotent requests to an authorized Gateway.
use super::{
    gateway_chat::{check_resume_policy, requested_policy},
    gateway_client::{Failure, GatewayClient, Transport},
    gateway_mutations::{Payload, PreparedMutations},
    gateway_owner_restart::{wait_for_successor, OpenError, Wait},
};
use crate::agent::session_source::{create_surface, CLI_FAMILY_SOURCES, ONESHOT_SOURCE};
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};

pub fn session_label(id: &str) -> &str {
    match id.strip_prefix("local-") {
        Some(rest)
            if rest.len() == 64
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) =>
        {
            &rest[..8]
        }
        _ => id,
    }
}

pub fn create_source(
    source: &str,
    offered: &[Value],
    explicit: bool,
    finite: bool,
) -> Result<String, &'static str> {
    let source = create_surface(source);
    if offered.is_empty() || offered.iter().any(|v| v == source) {
        return Ok(source.into());
    }
    if explicit {
        return Err("unsupported session source");
    }
    if finite && offered.iter().any(|s| s == ONESHOT_SOURCE) {
        return Ok(ONESHOT_SOURCE.into());
    }
    if offered.iter().any(|s| s == "cli") {
        Ok("cli".into())
    } else {
        Err("no CLI session source")
    }
}

pub fn create_params(
    launch: &Value,
    source: &str,
    cwd: &str,
    local_cwd: Option<&str>,
    title: Option<&str>,
    request_id: &str,
) -> Result<Value, &'static str> {
    if request_id.trim().is_empty() || source.is_empty() || !launch.is_object() {
        return Err("invalid session request");
    }
    if ["api_key", "base_url", "client_env", "headers", "token"]
        .iter()
        .any(|k| !launch[*k].is_null())
    {
        return Err("session credentials and endpoint overrides are not accepted");
    }
    let mut params = requested_policy(launch);
    for k in ["run_budget", "verbose"] {
        if !launch[k].is_null() && launch[k] != false {
            params[k] = launch[k].clone();
        }
    }
    params["source"] = json!(source);
    params["cwd"] = json!(cwd);
    params["row_cwd"] = json!(if CLI_FAMILY_SOURCES.contains(&source) {
        local_cwd.unwrap_or_default()
    } else {
        ""
    });
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        params["title"] = json!(t);
    }
    params["request_id"] = json!(request_id);
    Ok(params)
}

#[derive(Default)]
pub struct GatewaySessionStore {
    snapshots: BTreeMap<String, Value>,
    current: Option<String>,
    mutations: PreparedMutations,
}

impl GatewaySessionStore {
    pub fn current(&self) -> Option<&Value> {
        self.current.as_ref().and_then(|id| self.snapshots.get(id))
    }

    pub fn adopt(&mut self, snapshot: Value) -> Result<String, &'static str> {
        let id = snapshot["stored_session_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("invalid session snapshot")?
            .to_owned();
        self.snapshots.insert(id.clone(), snapshot);
        self.current = Some(id.clone());
        Ok(id)
    }

    pub fn attach<T: Transport>(
        &mut self,
        client: &mut GatewayClient<T>,
        id: &str,
        args: &Value,
        cwd: &str,
    ) -> Result<String, String> {
        if id.trim().is_empty() {
            return Err("missing session".into());
        }
        let snapshot = match self.snapshots.get(id) {
            Some(s) => s.clone(),
            None => client
                .call("session.resume", json!({"session_id":id}), None)
                .map_err(|e| e.reason().to_owned())?,
        };
        check_resume_policy(args, &snapshot, cwd)?;
        for key in ["run_budget", "verbose"] {
            if !args[key].is_null()
                && args[key] != false
                && args[key] != snapshot["info"]["launch_request"][key]
            {
                return Err(format!("resume retains frozen {key}"));
            }
        }
        self.adopt(snapshot).map_err(str::to_owned)
    }

    /// Use the already prepared parameters on every successor attempt. The connector
    /// must revalidate the profile and enforce the remaining overall time budget.
    pub fn create_through_restart<T: Transport>(
        &mut self,
        params: &Value,
        wait: &mut impl Wait,
        budget: Duration,
        mut connect: impl FnMut(Option<Duration>) -> Result<GatewayClient<T>, OpenError>,
    ) -> Result<String, OpenError> {
        if params["request_id"]
            .as_str()
            .is_none_or(|id| id.trim().is_empty())
        {
            return Err(Failure::NotSent.into());
        }
        let snapshot = wait_for_successor(wait, budget, |remaining| {
            let mut client = connect(remaining.map(|d| d.min(Duration::from_secs(2))))?;
            client
                .call(
                    "session.create",
                    params.clone(),
                    remaining.map(|d| d.as_secs().max(1)),
                )
                .map_err(OpenError::from)
        })?;
        self.adopt(snapshot)
            .map_err(|_| OpenError::Rpc(Failure::Disconnected))
    }

    /// Keep the mutation receipt until attach succeeds. An interrupted attach must
    /// not create a second child when the user retries the branch operation.
    pub fn branch<T: Transport>(
        &mut self,
        client: &mut GatewayClient<T>,
        parent: &str,
        title: Option<&str>,
    ) -> Result<String, String> {
        let body = if let Some(t) = title.filter(|s| !s.is_empty()) {
            json!({"title":t})
        } else {
            json!({})
        };
        let result = self
            .mutations
            .apply(client, parent, "branch", Payload::Fixed(&body), None)?;
        let child = result["branched_session_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("branch_failed")?;
        let selected = self.attach(client, child, &json!({}), "")?;
        self.mutations
            .acknowledge(parent, "branch", Payload::Fixed(&body));
        Ok(selected)
    }

    pub fn leave(&mut self, session: &str) {
        self.mutations.retire(session);
        self.snapshots.remove(session);
        if self.current.as_deref() == Some(session) {
            self.current = None;
        }
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("TERMINAL_CWD", InputType::Text, None),
        Input::new("TERMINAL_ENV", InputType::Text, None),
    ]
};

pub fn matches_reads(value: &str) -> bool {
    matches!(
        value,
        "get_session"
            | "get_session_title"
            | "get_session_by_title"
            | "resolve_resume_session_id"
            | "get_messages_as_conversation"
            | "get_resume_conversations"
            | "assert_resume_safe"
            | "is_kanban_owned_session"
            | "list_sessions_rich"
            | "search_sessions"
            | "get_next_title_in_lineage"
            | "get_handoff_state"
            | "get_meta"
            | "get_compression_tip"
            | "resolve_session_by_title"
            | "get_messages"
            | "session_count"
            | "sanitize_title"
            | "session_yolo_enabled"
            | "get_session_model_config_value"
    )
}

pub const ORDERED_LAUNCH_POLICY: &[&str] = &[
    "model",
    "provider",
    "toolsets",
    "reasoning",
    "api_key",
    "base_url",
    "max_turns",
    "ignore_rules",
    "checkpoints",
    "pass_session_id",
    "skills",
];

pub fn matches_generation_fenced(value: &str) -> bool {
    matches!(
        value,
        "delete" | "rewind" | "reset" | "branch" | "model" | "compress" | "workspace"
    )
}

pub fn matches_gateway_owned(value: &str) -> bool {
    matches!(
        value,
        "create_session"
            | "reopen_session"
            | "append_messages_batch"
            | "flush_token_counts"
            | "update_session_model"
            | "patch_session_model_config"
            | "maybe_auto_archive"
            | "maybe_auto_prune_and_vacuum"
            | "set_meta"
            | "update_token_counts"
            | "close"
    )
}

pub fn matches_counted_repairs(value: &str) -> bool {
    matches!(
        value,
        "prune_empty_ghost_sessions" | "finalize_orphaned_compression_sessions"
    )
}

crate::native::patterns::compiled!(
    CANONICAL_LOCAL_ID_PATTERN,
    r#"^local-([0-9a-f]{8})[0-9a-f]{56}$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        context_length,
        cwd,
        enabled_toolsets,
        mcp_servers || [],
        skills || {},
        tool_availability,
        tool_availability_warnings,
        tools || {},
    }
    Item {
        name => "",
        tools => [],
    }
    Snapshot {
        info || {},
        messages,
        session_id,
        subscription_id,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        toolsets,
    }
    LiveView {
        content,
    }
    Receipt {
        rewound_count || 0,
    }
    Target {
        row_id,
    }
}

crate::native::inputs::required! {
    Fields {
        toolsets,
    }
    Launch {
        run_budget,
    }
    Params {
        source,
    }
    Snapshot {
        execution_generation,
        revision,
        stored_session_id,
        subscription_id,
    }
    Target {
        row_id,
    }
    Tree {
        path,
    }
    WtInfo {
        path,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Info {
        tools ["tools"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Availability {
        unavailable_toolsets => [],
    }
    Described {
        session_create,
    }
    Launch {
        run_budget,
        verbose,
    }
    Prepared {
        child,
        mutate,
        params,
    }
    Receipt {
        branched_session_id,
    }
    Tree {
        path,
    }
}

crate::native::inputs::edits! {
    Policy {
        pop_source remove ["source"] => null,
    }
}

crate::native::inputs::assign! {
    Fence {
        set_expected_generation ["expected_generation"],
    }
    Fields {
        set_toolsets ["toolsets"],
    }
    Params {
        set_cwd ["cwd"],
        set_request_id ["request_id"],
        set_row_cwd ["row_cwd"],
        set_source ["source"],
        set_title ["title"],
    }
    Policy {
        set_run_budget ["run_budget"],
        set_verbose ["verbose"] => true,
    }
    Prepared {
        set_child ["child"],
        set_params ["params"],
    }
}

crate::native::inputs::checks! {
    Launch {
        has_verbose ["verbose"] truthy,
        run_budget_is_not_null ["run_budget"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_attaching_a_branch_does_not_issue_a_second_mutation() {
        #[derive(Default)]
        struct Rpc(usize, usize);
        impl Transport for Rpc {
            fn authorize(&self, _: &str, _: &Value) -> bool {
                true
            }
            fn request_id(&mut self) -> String {
                "branch-request".into()
            }
            fn exchange(
                &mut self,
                req: &Value,
                _: u64,
                receive: &mut dyn FnMut(&[u8]) -> Result<bool, Failure>,
            ) -> Result<(), Failure> {
                let result = match req["method"].as_str().unwrap() {
                    "session.mutate" => {
                        self.0 += 1;
                        assert_eq!(req["params"]["expected_revision"], 3);
                        assert_eq!(req["params"]["expected_generation"], 4);
                        json!({"branched_session_id":"child"})
                    }
                    "session.resume" if req["params"]["session_id"] == "child" => {
                        self.1 += 1;
                        if self.1 == 1 {
                            return Err(Failure::Disconnected);
                        }
                        json!({"stored_session_id":"child"})
                    }
                    "session.resume" => {
                        json!({"stored_session_id":"parent","revision":3,"execution_generation":4})
                    }
                    _ => panic!(),
                };
                let reply = json!({"id":req["id"],"result":result});
                receive(reply.to_string().as_bytes())?;
                Ok(())
            }
        }
        let mut store = GatewaySessionStore::default();
        let mut c = GatewayClient::new(Rpc::default());
        assert!(store.branch(&mut c, "parent", None).is_err());
        assert_eq!(store.branch(&mut c, "parent", None).unwrap(), "child");
        assert_eq!((c.transport.0, c.transport.1), (1, 2));
    }

    #[test]
    fn labels_only_shorten_canonical_ids() {
        assert_eq!(
            session_label(&format!("local-{}", "a".repeat(64))),
            "aaaaaaaa"
        );
        assert_eq!(session_label("local-abc"), "local-abc");
    }

    #[test]
    fn source_fallback_and_local_directory_are_bounded() {
        let sources = [json!("cli"), json!("oneshot")];
        assert_eq!(
            create_source("desktop", &sources, false, true).unwrap(),
            "oneshot"
        );
        assert!(create_source("desktop", &sources, true, true).is_err());
        let params =
            create_params(&json!({}), "gui", "/remote", Some("/private"), None, "one").unwrap();
        assert_eq!(params["row_cwd"], "");
        assert!(create_params(&json!({"api_key":"x"}), "cli", "", None, None, "one").is_err());
    }

    #[test]
    fn invalid_snapshot_does_not_replace_the_current_one() {
        let mut store = GatewaySessionStore::default();
        store.adopt(json!({"stored_session_id":"a"})).unwrap();
        assert!(store.adopt(json!({})).is_err());
        assert_eq!(store.current().unwrap()["stored_session_id"], "a");
        store.leave("a");
        assert!(store.current().is_none());
    }
}
