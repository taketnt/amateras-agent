//! Explicit local plugin publication. Never fetch, activate, or install dependencies while inspecting.
use super::plugins_admission::Publisher;
use super::plugins_cmd_git::{canonical_source, normalize_exact_revision};
use serde_json::{json, Value};

/// Local snapshots must come from trusted inventory, not from command-line JSON.
/// Publisher::publish_explicit must re-check generation, artifact digest, source,
/// approval and dependency union under one profile lock before an atomic swap.
pub trait PluginHost: Publisher {
    fn snapshot(&self) -> Result<Value, &'static str>;
    fn authorize(&mut self, proposal: &Value) -> bool;
}

pub fn adopted(name: &str) -> bool {
    crate::providers::ADOPTED_PROVIDERS.contains(&name)
        || matches!(
            name,
            "slack"
                | "line"
                | "teams"
                | "a2a"
                | "google_chat"
                | "exa"
                | "disk-cleanup"
                | "kanban"
                | "security-guidance"
        )
}

pub fn plugin_name(args: &Value) -> Result<&str, &'static str> {
    let id = args["name"]
        .as_str()
        .or_else(|| args["identifier"].as_str())
        .ok_or("plugin name required")?;
    if !adopted(id) || args["identifier"].as_str().is_some_and(|s| s != id) {
        return Err("unsupported or ambiguous plugin");
    }
    Ok(id)
}

pub(crate) fn snapshot_generation(snapshot: &Value) -> Result<u64, &'static str> {
    if !snapshot["installed"].is_object() {
        return Err("local inventory unavailable");
    }
    snapshot["generation"]
        .as_u64()
        .ok_or("missing inventory generation")
}

pub(crate) fn publish(
    host: &mut dyn PluginHost,
    args: &Value,
    proposal: &Value,
) -> Result<Value, &'static str> {
    if (proposal["action"] != "update" && args["yes"] != true) || !host.authorize(proposal) {
        return Err("explicit local approval required");
    }
    host.publish_explicit(proposal)
        .map_err(|_| "publication not confirmed; inspect local state before retrying")?;
    Ok(
        json!({"ok":true,"name":proposal["name"],"action":proposal["action"],"revision":proposal["revision"]}),
    )
}

fn surface(manifest: &Value) -> Value {
    let mut output = json!({});
    for key in [
        "capabilities",
        "provides_tools",
        "provides_hooks",
        "requires_auth",
        "requires_env",
        "provides_middleware",
        "provides_model_providers",
    ] {
        let labels: Vec<_> = manifest[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().or_else(|| v["name"].as_str()))
            .collect();
        output[key] = json!(labels);
    }
    output
}

pub(crate) fn stage_proposal(
    snapshot: &Value,
    args: &Value,
    update: bool,
) -> Result<Value, &'static str> {
    let generation = snapshot_generation(snapshot)?;
    let name = plugin_name(args)?;
    let old = &snapshot["installed"][name];
    let staged = &snapshot["staged"][name];
    if !staged.is_object()
        || staged["manifest"]["name"] != name
        || staged["verified"] != true
        || staged["compatible"] != true
        || staged["revoked"] != false
        || staged["local"] != true
    {
        return Err("no compatible verified local artifact");
    }
    let digest = staged["digest"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("missing verified artifact digest")?;
    let scan = staged["scan"].as_str().unwrap_or("");
    if !(scan == "clean" || (scan == "caution" && args["force"] == true)) {
        return Err("plugin scan blocked publication");
    }
    let repo = staged["repo"].as_str().ok_or("missing repository")?;
    if repo.contains(['@', '?', '#']) {
        return Err("private repository data forbidden");
    }
    let source = canonical_source(repo, staged["subdir"].as_str())?;
    let revision = normalize_exact_revision(staged["revision"].as_str().unwrap_or(""))?;
    let pin = args.get("ref").filter(|v| !v.is_null());
    if let Some(v) = pin {
        if normalize_exact_revision(v.as_str().unwrap_or(""))? != revision {
            return Err("requested revision is not staged");
        }
    }
    if update && (old.is_null() || old["pinned"] == true || pin.is_some()) {
        return Err("missing or pinned plugin");
    }
    if !old.is_null() {
        if !update && args["force"] != true {
            return Err("plugin already installed");
        }
        if !matches!(old["class"].as_str(), Some("catalog" | "git"))
            || old["source"] != source.as_str()
            || old["running"] != false
            || old["dirty"] != false
            || old["revoked"] != false
            || old["manifest"]["update_url"] != old["update_url"]
        {
            return Err("unsafe replacement or provenance drift");
        }
        normalize_exact_revision(old["revision"].as_str().unwrap_or(""))?;
    }
    let catalog = staged["class"] == "catalog";
    if !(catalog || staged["class"] == "git")
        || (catalog && staged["catalog_pin"] != revision.as_str())
        || (update && old["class"] != staged["class"])
    {
        return Err("unverified catalog pin or source class change");
    }
    Ok(json!({
        "action":if update { "update" } else { "install" },
        "name":name,"generation":generation,"expected_revision":old["revision"],
        "source":source,"class":staged["class"],"revision":revision,"digest":digest,"scan":scan,
        "pinned":pin.is_some(),"previous_surface":surface(&old["manifest"]),
        "surface":surface(&staged["manifest"]),"preserve_local_settings":true,
        "enable":false,"grant_capabilities":false,"install_dependencies":false
    }))
}

pub fn cmd_install(host: &mut dyn PluginHost, args: &Value) -> Result<Value, &'static str> {
    let proposal = stage_proposal(&host.snapshot()?, args, false)?;
    publish(host, args, &proposal)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        pin || "",
        revision,
        sha || "",
    }
}

pub const ENABLE_RACE_ATTEMPTS: usize = 3;

crate::native::inputs::fields! {
    @module runtime_inputs;
    InstalledManifest {
        name,
    }
    Manifest {
        update_url,
    }
    Outcome {
        ok,
    }
    Spec {
        description => "",
        url => "",
    }
}

crate::native::inputs::required! {
    Catalog {
        name,
    }
    Manifest {
        update_url,
    }
    Outcome {
        enabled,
    }
    Record {
        pinned,
        revision,
        source,
    }
    Spec {
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Prior {
        pinned,
        revision || "old",
        source,
    }
}

crate::native::inputs::assign! {
    Record {
        set_allow_removed ["allow_removed"] => true,
        set_catalog ["catalog"],
        set_update_url ["update_url"],
    }
}

crate::native::inputs::checks! {
    Manifest {
        has_update_url ["update_url"] truthy,
    }
    Outcome {
        ok_is_false ["ok"] eq => false,
    }
    Prior {
        pinned_is_true ["pinned"] eq => true,
    }
}

crate::native::inputs::normalized! {
    Record {
        pin_lower ["pin"] lower true true => "",
        sha_lower ["sha"] lower true true => "",
    }
}

/// A request to enable or grant access is separate from publication itself.
/// The publisher must validate consent again against the installed tree before
/// applying either request. Never infer consent from a force replacement.
pub fn agent_install_plan(
    source: &super::plugins_cmd_inspect::ReviewedSource<'_>,
    params: &Value,
) -> Result<Value, &'static str> {
    use super::{plugin_capabilities::validate_install_consent, plugins_cmd_inspect::text_param};
    let name = source.name;
    let old = &source.snapshot["installed"][name];
    if source.report["agent"] != true {
        return Err("missing_agent");
    }
    let force = params["force"] == true;
    if !old.is_null() {
        if !force {
            return Err("exists");
        }
        if old["owned"] != true
            || old["manifest"]["name"] != name
            || old["class"] != source.staged["class"]
            || old["pinned"] != false
            || old["held_with_ref"] == true
        {
            return Err("protected_install");
        }
    }
    let reference = text_param(params, "ref")?;
    let sha = source.report["sha"].as_str().ok_or("source_moved")?;
    let inspected = text_param(params, "inspected_sha")?;
    if !source.catalog && reference.is_empty() && inspected.is_empty() {
        return Err("review_required");
    }
    for revision in [reference, inspected] {
        if !revision.is_empty() && !revision.eq_ignore_ascii_case(sha) {
            return Err("source_moved");
        }
    }
    let mut args = json!({"name":name,"force":force});
    if !reference.is_empty() && !source.catalog {
        args["ref"] = json!(reference);
    }
    let mut plan = stage_proposal(source.snapshot, &args, false)?;
    let consent = &params["capability_consent"];
    if !consent.is_null() {
        let manifest = &source.staged["manifest"];
        if source.report.get("capabilities").is_none()
            || consent.as_object().is_none_or(|m| m.len() != 2)
            || validate_install_consent(manifest, sha, consent).is_err()
        {
            return Err("source_moved");
        }
        plan["capability_consent"] = consent.clone();
        plan["reviewed_capabilities"] = source.report["capabilities"]["declared"].clone();
    }
    plan["force"] = json!(force);
    plan["requested_enable"] = json!(params["enable"].as_bool().unwrap_or(true));
    plan["catalog_name"] = json!(source.catalog.then_some(name));
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dangerous_scan_cannot_be_forced() {
        let mut snapshot = json!({"generation":1,"installed":{},"staged":{"exa":{
            "manifest":{"name":"exa"},"verified":true,"compatible":true,"revoked":false,"local":true,
            "digest":"b".repeat(64),"scan":"dangerous","repo":"https://example.org/group/exa",
            "revision":"a".repeat(40),"class":"git"}}});
        let args = json!({"identifier":"exa","force":true});
        assert!(stage_proposal(&snapshot, &args, false).is_err());
        snapshot["staged"]["exa"]["scan"] = json!("clean");
        assert_eq!(
            stage_proposal(&snapshot, &args, false).unwrap()["enable"],
            false
        );
    }

    #[test]
    fn refuses_unapproved_and_conflicting_identifiers() {
        assert!(plugin_name(&json!({"name":"unknown"})).is_err());
        assert!(plugin_name(&json!({"name":"exa","identifier":"line"})).is_err());
    }
}
