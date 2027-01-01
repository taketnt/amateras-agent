//! Local catalog snapshots. Only a trusted UI can request a plan and the host must recheck it before installation.
use super::{
    contract::{Actor, SettleReason, TargetState},
    operation::{ConnectionOperation, Target},
};
use crate::approval::context::{ApprovalContext, ScopedGate};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub fn display(id: &str) -> String {
    let leaf = id.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let parts = leaf
        .split(['-', '_'])
        .filter_map(|s| {
            let mut chars = s.chars();
            let first = chars.next()?;
            Some(first.to_uppercase().to_string() + &chars.as_str().to_lowercase())
        })
        .collect::<Vec<_>>()
        .join(" ");
    if parts.is_empty() {
        id.into()
    } else {
        parts
    }
}
pub fn first_sentence(text: &str) -> String {
    let body = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((a, _)) = body.split_once(". ") {
        format!("{a}.")
    } else {
        body
    }
}
pub fn valid_pin(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}
#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub tier: String,
    pub platforms: Vec<String>,
    pub installed: bool,
    pub repo: String,
    pub sha: String,
    pub required_env: Vec<String>,
    pub compatible: bool,
    pub revoked: bool,
}
impl Entry {
    pub fn row(&self) -> Value {
        let tier = if self.tier == "official" || self.kind == "plugin" && self.tier == "verified" {
            self.tier.as_str()
        } else {
            "community"
        };
        let label = if self.kind == "skill" && !self.title.is_empty() {
            self.title.clone()
        } else {
            display(&self.id)
        };
        json!({"id":self.id,"kind":self.kind,"display":label,"tier":tier,"platforms":self.platforms,"installed":self.installed})
    }
    fn validate(&self) -> Result<(), &'static str> {
        if !self.compatible
            || self.revoked
            || !valid_pin(&self.sha)
            || self.repo.trim().is_empty()
            || !self
                .required_env
                .iter()
                .all(|s| super::targets::valid_env_key(s))
        {
            return Err("catalog item revoked, unavailable, or unpinned");
        }
        Ok(())
    }
}
pub struct Runner {
    op: ConnectionOperation,
    entries: BTreeMap<String, Entry>,
}
impl Runner {
    pub fn prepare(mut op: ConnectionOperation, entries: &[Entry]) -> Result<Self, &'static str> {
        let mut accepted = BTreeMap::new();
        let names: Vec<_> = op
            .targets()
            .iter()
            .map(|t| (t.kind.clone(), t.name.clone()))
            .collect();
        for (kind, id) in names {
            let mut matches = entries.iter().filter(|e| e.kind == kind && e.id == id);
            if let (Some(e), None) = (matches.next(), matches.next()) {
                if e.validate().is_ok() {
                    accepted.insert(id, e.clone());
                    continue;
                }
            }
            op.transition(
                &id,
                TargetState::Failed,
                Actor::BackendWatcher,
                Some("catalog entry unavailable"),
            )?;
        }
        Ok(Self {
            op,
            entries: accepted,
        })
    }
    pub fn operation(&self) -> &ConnectionOperation {
        &self.op
    }
    pub fn request_payload(&self) -> Value {
        let mut v = self.op.request_payload();
        for item in v["targets"].as_array_mut().into_iter().flatten() {
            if let Some(e) = item["name"]
                .as_str()
                .and_then(|name| self.entries.get(name))
            {
                item["display"] = if e.title.is_empty() {
                    json!(display(&e.id))
                } else {
                    json!(e.title)
                };
                item["description"] = json!(first_sentence(&e.description));
                item["repo"] = json!(e.repo);
                item["sha"] = json!(e.sha);
                item["target_profile"] = json!(self.op.profile());
                item["tier"] = e.row()["tier"].clone();
                item["required_env"] = Value::Array(
                    e.required_env
                        .iter()
                        .map(|s| json!({"name":s,"secret":true,"required":false}))
                        .collect(),
                );
            }
        }
        v
    }
    pub fn apply_answer(
        &mut self,
        answer: &Value,
        now: f64,
        ctx: &ApprovalContext,
        gate: &mut ScopedGate,
        confirm: impl Fn(&Value) -> bool,
    ) -> Result<Vec<Value>, &'static str> {
        if self.op.settled()
            || !now.is_finite()
            || self.op.session() != ctx.session_key
            || answer["op_id"] != self.op.id()
            || answer["seq"] != self.op.snapshot()["seq"]
        {
            return Err("stale catalog approval");
        }
        if self.op.remaining_seconds(now) <= 0.0 {
            self.op.settle(SettleReason::Deadline, now);
            return Err("catalog deadline expired");
        }
        let mut plans = Vec::new();
        let mut decisions = vec![];
        let mut seen = std::collections::BTreeSet::new();
        for response in answer["targets"]
            .as_array()
            .ok_or("expected target answers")?
        {
            let id = response["name"].as_str().ok_or("missing catalog target")?;
            if !seen.insert(id) {
                return Err("duplicate decision");
            }
            let t = self.op.target(id).ok_or("unknown target")?;
            if !matches!(t.state(), TargetState::Pending | TargetState::Failed) {
                return Err("target is no longer awaiting approval");
            }
            if response["status"] == "skipped" {
                decisions.push((id, TargetState::Skipped, Actor::User));
                continue;
            }
            if response["status"] != "approved" {
                return Err("explicit decision required");
            }
            let e = self.entries.get(id).ok_or("unknown item")?;
            e.validate()?;
            let options = &response["env"];
            if !options.is_null()
                && (!options.is_object()
                    || options
                        .as_object()
                        .into_iter()
                        .flat_map(|m| m.keys())
                        .any(|k| {
                            !matches!(
                                k.as_str(),
                                "force"
                                    | "enable"
                                    | "agent_half"
                                    | "desktop_half"
                                    | "target_profile"
                                    | "ref"
                            )
                        }))
            {
                return Err("credential entry not supported");
            }
            for flag in ["force", "enable", "agent_half", "desktop_half"] {
                if let Some(v) = options.get(flag) {
                    if v != "1" && v != "0" {
                        return Err("expected string flag 0 or 1");
                    }
                }
            }
            if options["agent_half"] == "0"
                || !options["target_profile"].is_null()
                    && options["target_profile"] != self.op.profile()
                || !options["ref"].is_null() && options["ref"] != e.sha
            {
                return Err("installation scope changed");
            }
            let plan = json!({"kind":e.kind,"id":id,"profile":self.op.profile(),"ref":e.sha,"repo":e.repo,"force":options["force"]=="1","enable":options["enable"]!="0"});
            if !confirm(&plan) {
                return Err("catalog change refused");
            }
            gate.authorize(
                ctx,
                "manage_catalog",
                &json!({"action":"install","items":[plan]}),
            )?;
            plans.push(plan);
            decisions.push((
                id,
                TargetState::Initiated,
                if t.state() == TargetState::Failed {
                    Actor::User
                } else {
                    Actor::BackendWatcher
                },
            ));
        }
        if answer["settled_by"] == "continue" && !plans.is_empty() {
            return Err("conflicting approval and settlement");
        }
        for (id, to, actor) in decisions {
            self.op.transition(id, to, actor, Some(""))?;
        }
        if !self.op.settle_if_all_resolved(now) && answer["settled_by"] == "continue" {
            self.op.settle(SettleReason::Continue, now);
        }
        Ok(plans)
    }
    pub fn observe(
        &mut self,
        id: &str,
        ok: bool,
        detail: &str,
        now: f64,
    ) -> Result<(), &'static str> {
        if self.op.target(id).map(Target::state) != Some(TargetState::Initiated) || !now.is_finite()
        {
            return Err("unexpected installation result");
        }
        if self.op.remaining_seconds(now) <= 0.0 {
            self.op.settle(SettleReason::Deadline, now);
            return Err("catalog deadline expired");
        }
        self.op.transition(
            id,
            if ok {
                TargetState::Connected
            } else {
                TargetState::Failed
            },
            Actor::BackendWatcher,
            Some(detail),
        )?;
        self.op.settle_if_all_resolved(now);
        Ok(())
    }
}

crate::native::patterns::compiled!(COMMIT_SHA_PATTERN, r#"^[0-9a-fA-F]{40}$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        env,
        name || "",
        status || "",
    }
    Result {
        error || "the install failed",
        ok,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        settled_by,
        targets,
    }
    LockEntry {
        metadata || {},
        source,
    }
    Meta {
        description || "",
        identifier,
        name,
        source,
    }
    Outcome {
        activation || {},
        already_installed,
        enabled => true,
        missing_env,
        upstream_repo,
    }
}

crate::native::inputs::required! {
    After {
        name,
    }
    Before {
        name,
    }
    Options {
        enable,
        force,
        ref_field ["ref"],
    }
    Outcome {
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    After {
        updated_at,
    }
    Approved {
        enable,
        force,
        target_profile || "",
    }
    Before {
        updated_at,
    }
    Live {
        mcp_servers || [],
        skills,
    }
    Server {
        connected,
        tools,
    }
}

crate::native::inputs::assign! {
    Extra {
        set_skill ["skill"],
    }
    Row {
        set_platforms ["platforms"],
        set_subdir ["subdir"],
    }
}

crate::native::inputs::checks! {
    Outcome {
        has_already_installed ["already_installed"] truthy,
    }
    Result {
        has_ok ["ok"] truthy,
    }
}

crate::native::inputs::normalized! {
    Approved {
        target_profile_strip ["target_profile"] trim false true => "",
    }
    Entry {
        name_strip ["name"] trim true true => "",
        status_lower ["status"] lower true true => "",
    }
}
