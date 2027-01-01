//! Update only to an explicitly approved local artifact. Pinned or modified trees stay intact.
use super::plugins_cmd_install::{plugin_name, publish, stage_proposal, PluginHost};
use serde_json::{json, Value};

pub(crate) fn update_one(
    host: &mut dyn PluginHost,
    args: &Value,
    checked: Option<&Value>,
) -> Result<Value, &'static str> {
    let name = plugin_name(args)?;
    let snapshot = host.snapshot()?;
    let proposal = stage_proposal(&snapshot, args, true)?;
    if let Some(row) = checked {
        if row["name"] != name
            || proposal["expected_revision"] != row["current"]
            || proposal["revision"] != row["latest"]
        {
            return Err("checked plugin revision changed");
        }
    }
    if proposal["expected_revision"] == proposal["revision"] {
        return Ok(json!({"ok":true,"name":name,"status":"current"}));
    }
    let mut receipt = publish(host, args, &proposal)?;
    receipt["status"] = json!("updated");
    Ok(receipt)
}

pub fn cmd_update(host: &mut dyn PluginHost, args: &Value) -> Result<Value, &'static str> {
    if args["yes"] == true {
        return Err("--yes applies only to update-all");
    }
    update_one(host, args, None)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        update_url || null,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    InstallRecord {
        allow_removed,
        pinned,
        revision,
        source,
    }
    Manifest {
        name,
    }
    Rec {
        revision,
    }
    UpdatedManifest {
        name,
    }
}

crate::native::inputs::assign! {
    Row {
        set_update_url ["update_url"],
    }
}

crate::native::inputs::checks! {
    InstallRecord {
        allow_removed_is_true ["allow_removed"] eq => true,
        pinned_is_true ["pinned"] eq => true,
    }
}

/// Gateway decisions carry only public review data or a private publication
/// proposal. The latter must never be returned as a client result.
#[derive(Debug)]
pub enum UpdateDecision {
    Current,
    Review(Value),
    Publish(Value),
}

pub fn review_update(
    snapshot: &Value,
    name: &str,
    accept: bool,
    force: bool,
) -> Result<UpdateDecision, &'static str> {
    use super::plugins_cmd_catalog::capability_changes;
    use super::plugins_cmd_git::normalize_exact_revision;
    use super::plugins_cmd_install::snapshot_generation;
    snapshot_generation(snapshot)?;
    let old = &snapshot["installed"][name];
    let next = &snapshot["staged"][name];
    if old["held_with_ref"] == true
        || old["pinned"] != false
        || old["owned"] != true
        || old["manifest"]["name"] != name
        || old["manifest"]["update_url"] != next["manifest"]["update_url"]
    {
        return Err("unmanaged or held installation");
    }
    let args = json!({"name":name,"force":force});
    let proposal = match stage_proposal(snapshot, &args, true) {
        Ok(plan) => plan,
        Err("plugin scan blocked publication") => {
            let verdict = match next["scan"].as_str() {
                Some("caution") => "caution",
                Some("dangerous") => "dangerous",
                _ => "blocked",
            };
            return Ok(UpdateDecision::Review(
                json!({"name":name,"ok":false,"scan_blocked":true,
                "scan_verdict":verdict,"scan_findings":[],"error":"Plugin scan requires review"}),
            ));
        }
        Err(e) => return Err(e),
    };
    let current = normalize_exact_revision(old["revision"].as_str().unwrap_or(""))?;
    if proposal["revision"] == current {
        return Ok(UpdateDecision::Current);
    }
    let delta = capability_changes(&old["manifest"], &next["manifest"]);
    let changes = delta.as_object().ok_or("invalid capability changes")?;
    if !changes.is_empty() && !accept {
        let mut lines = Vec::new();
        for (key, values) in changes {
            let labels = values
                .as_array()
                .ok_or("invalid additions")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| {
                            !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
                        })
                        .ok_or("invalid capability label")
                })
                .collect::<Result<Vec<_>, _>>()?;
            lines.push(format!("{key}: {}", labels.join(", ")));
        }
        return Ok(UpdateDecision::Review(
            json!({"name":name,"ok":false,"sha":proposal["revision"],
            "consent_required":true,"delta":delta,"delta_lines":lines,"error":"Additional capabilities require review"}),
        ));
    }
    let mut plan = proposal;
    plan["capability_changes"] = delta;
    plan["accept_capabilities"] = json!(accept);
    plan["force"] = json!(force);
    Ok(UpdateDecision::Publish(plan))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_or_dirty_plugins_are_held() {
        let mut state = json!({"generation":3,"installed":{"exa":{"pinned":true,"class":"git",
            "running":false,"source":"https://example.org/org/exa","revision":"b".repeat(40),"revoked":false,"dirty":false}},
            "staged":{"exa":{"manifest":{"name":"exa"},"revoked":false,"local":true,"verified":true,
                "compatible":true,"scan":"clean","class":"git","repo":"https://example.org/org/exa",
                "digest":"b".repeat(64),"revision":"a".repeat(40)}}});
        let args = json!({"name":"exa","force":true});
        assert!(stage_proposal(&state, &args, true).is_err());
        state["installed"]["exa"]["pinned"] = json!(false);
        assert!(stage_proposal(&state, &args, true).is_ok());
        state["installed"]["exa"]["dirty"] = json!(true);
        assert!(stage_proposal(&state, &args, true).is_err());
    }
}
