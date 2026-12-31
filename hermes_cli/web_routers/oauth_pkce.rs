use serde_json::{json, Value};
pub fn account_card_extras(value: &Value) -> Value {
    let mut out = json!({});
    for key in [
        "subtitle",
        "plan_notice",
        "connections_label",
        "sign_in_label",
        "sign_out_label",
        "sign_out_confirm",
        "disconnect_label",
        "disconnect_confirm",
    ] {
        if let Some(text) = value[key].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            out[key] = text.into()
        }
    }
    out
}
#[derive(Default)]
pub struct Completion {
    claimed: bool,
    done: bool,
}
impl Completion {
    pub fn claim_submit(&mut self) -> bool {
        if self.claimed || self.done {
            return false;
        }
        self.claimed = true;
        true
    }
    pub fn finish(&mut self, manual: bool) -> bool {
        if self.done || manual != self.claimed {
            return false;
        }
        self.done = true;
        true
    }
}
