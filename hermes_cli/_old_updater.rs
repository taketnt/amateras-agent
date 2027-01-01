//! Historical update handoff. Explicit state replaces interpreter stack inspection.
use super::{
    _update_takeover::Completion,
    update_serve_resume::{resume, ResumeHost},
};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Default)]
pub struct HistoricalUpdate {
    pub active: bool,
    pub resumes: Vec<Value>,
    pub receipt: Option<Value>,
    result: Option<i32>,
}

impl HistoricalUpdate {
    pub fn stop_for_relaunch(
        &mut self,
        incomplete: bool,
        run: impl FnOnce() -> Result<Completion, String>,
    ) -> Result<i32, String> {
        if incomplete {
            return Ok(1);
        }
        if let Some(code) = self.result {
            return Ok(code);
        }
        if !self.active {
            return Err("retired hook outside an active update".into());
        }
        self.result = Some(1);
        let done = run()?;
        if done.resume_handled {
            for token in self.resumes.iter_mut().filter(|v| v.is_object()) {
                token["resume_needed"] = Value::Bool(false);
            }
        }
        if done.receipt_handled {
            self.receipt = None;
        }
        self.result = Some(done.code);
        Ok(done.code)
    }
}

pub fn relaunch_stopped_serves(
    root: &Path,
    home: &Path,
    token: &mut Value,
    host: &mut impl ResumeHost,
) -> Result<(), String> {
    if token["pending"] != true {
        return Ok(());
    }
    if !root.is_absolute() || !home.is_absolute() || !token["entries"].is_array() {
        return Err("incomplete local recovery identity".into());
    }
    if !resume(
        &json!({"root":root,"home":home,"stopped_serves":token}),
        host,
    )? {
        return Err("serve recovery remains pending".into());
    }
    token["pending"] = Value::Bool(false);
    Ok(())
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::native::failure::named! {
    RetiredUpdaterHook: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        plan,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Completed {
        receipt_handled,
        resume_handled,
        serves_handled,
    }
    Found {
        pre_update_plan ["_pre_update_plan"],
    }
}

crate::native::inputs::checks! {
    Completed {
        has_receipt_handled ["receipt_handled"] truthy,
        has_resume_handled ["resume_handled"] truthy,
        serves_handled_is_true ["serves_handled"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn no_duplicate_child_or_unacknowledged_cleanup() {
        let mut old = HistoricalUpdate::default();
        old.active = true;
        old.resumes.push(json!({"resume_needed":true}));
        old.receipt = Some(json!({}));
        let done = Completion {
            receipt_handled: true,
            finish_owed: true,
            ..Default::default()
        };
        assert_eq!(old.stop_for_relaunch(false, || Ok(done)), Ok(0));
        assert!(old.receipt.is_none());
        assert_eq!(old.resumes[0]["resume_needed"], true);
        assert_eq!(old.stop_for_relaunch(false, || panic!()), Ok(0));
    }
}
