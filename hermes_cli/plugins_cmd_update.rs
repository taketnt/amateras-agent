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
