//! Effects describe what must be approved. They never grant a permission.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
const CHANNELS: &[&str] = &[
    "channel",
    "channel_id",
    "channel_name",
    "conversation",
    "user",
    "user_id",
];
const RECIPIENTS: &[&str] = &[
    "to",
    "recipient",
    "recipient_email",
    "recipients",
    "cc",
    "bcc",
    "extra_recipients",
    "to_email",
    "cc_emails",
    "bcc_emails",
    "to_recipients",
    "cc_recipients",
    "bcc_recipients",
];
const ATTACHMENTS: &[&str] = &["attachment", "attachments", "file", "files"];
const INDIRECT: &[&str] = &[
    "thread_id",
    "threadId",
    "draft_id",
    "draftId",
    "message_id",
    "messageId",
    "conversation_id",
    "in_reply_to",
    "reply_to_message_id",
];
const EXTRA: &[&str] = &[
    "connector_alias",
    "account",
    "account_id",
    "connection_id",
    "from",
    "from_email",
    "ts",
    "thread_ts",
];
pub const SEND: &str = "send";
pub const DELETE: &str = "delete";
pub const DRAFT: &str = "draft";
#[derive(Clone, PartialEq, Eq)]
pub struct Effect {
    pub action: &'static str,
    pub recipients: Vec<String>,
    pub account: Option<String>,
    pub reversible: Option<bool>,
    pub unreadable: Vec<String>,
    pub connector: String,
    pub operation: String,
    pub complete: bool,
    epoch: Option<u64>,
}
impl Effect {
    pub fn to_wire(&self) -> Value {
        json!({"action":self.action,"recipients":self.recipients,"account":self.account,"reversible":self.reversible,"unreadable":self.unreadable})
    }
    pub fn fingerprint(&self) -> String {
        let mut recipients = self.recipients.clone();
        recipients.sort();
        let names = recipients
            .iter()
            .map(|s| json!(s).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let text = format!(
            "[{}, {}, {}, [{}], {}]",
            json!(self.connector),
            json!(self.operation),
            json!(self.action),
            names,
            json!(self.account)
        );
        format!("{:x}", Sha256::digest(text.as_bytes()))[..12].into()
    }
    pub fn reusable(&self) -> bool {
        self.complete && !self.recipients.is_empty() && self.account.is_some()
    }
    pub fn decision_scope(&self) -> String {
        if let (Some(_), Some(epoch)) = (&self.account, self.epoch) {
            format!("\0account-record:{epoch}")
        } else {
            String::new()
        }
    }
    pub fn account_current(&self, accounts: &Accounts) -> bool {
        self.account.is_none()
            || accounts
                .records
                .get(&self.connector)
                .is_some_and(|r| r.account == self.account && Some(r.epoch) == self.epoch)
    }
}
pub fn redact_effect(effect: &Value, redact: impl Fn(&str) -> String) -> Option<Value> {
    if !effect.is_object() {
        return None;
    }
    let list = |k: &str| {
        effect[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(&redact)
            .collect::<Vec<_>>()
    };
    Some(
        json!({"action":effect["action"].as_str().map(&redact),"account":effect["account"].as_str().map(&redact),
        "reversible":effect["reversible"].as_bool(),"recipients":list("recipients"),"unreadable":list("unreadable")}),
    )
}
pub fn parse_connector_name(name: &str) -> Option<(&str, &str)> {
    let (connector, tool) = name.strip_prefix("connectors__")?.split_once("__")?;
    if connector.is_empty()
        || tool.is_empty()
        || name
            .chars()
            .any(|c| c.is_whitespace() || c == '\u{feff}' || c.is_control())
    {
        return None;
    }
    Some((connector, tool))
}
fn collect_one(v: &Value, out: &mut Vec<String>) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => {
            for item in s.split([',', ';']).map(str::trim).filter(|v| !v.is_empty()) {
                if !out.iter().any(|x| x == item) {
                    out.push(item.into());
                }
            }
            true
        }
        Value::Object(_) => {
            let address = v
                .get("emailAddress")
                .or_else(|| v.get("email_address"))
                .unwrap_or(v);
            address
                .get("email")
                .or_else(|| address.get("address"))
                .is_some_and(|a| !a.is_null() && collect_one(a, out))
        }
        Value::Array(a) => {
            let mut read = true;
            for item in a {
                let mut values = vec![];
                read &= collect_one(item, &mut values) && !values.is_empty();
                for s in values {
                    if !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
            read
        }
        _ => false,
    }
}
fn attachments(args: &Value) -> Vec<String> {
    let mut names = vec![];
    for &k in ATTACHMENTS {
        let v = &args[k];
        for item in v
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(v))
        {
            let name = if item.is_object() {
                ["name", "filename", "path", "s3key"]
                    .iter()
                    .filter_map(|k| item[*k].as_str())
                    .find(|s| !s.is_empty())
                    .unwrap_or("attachment")
            } else {
                item.as_str().unwrap_or("")
            };
            if !name.trim().is_empty() {
                names.push(name.trim().rsplit('/').next().unwrap_or("").into());
            }
        }
    }
    names
}
fn stem(s: &str) -> &str {
    let words = [
        "GET", "LIST", "FETCH", "SEARCH", "CREATE", "UPDATE", "SAVE", "SEND", "POST", "REPLY",
        "FORWARD", "DELETE", "PURGE", "EMPTY", "TRASH", "DRAFT", "SCHEDULE", "MESSAGE",
    ];
    if words.contains(&s) {
        return s;
    }
    for end in ["S", "ES"] {
        if let Some(word) = s.strip_suffix(end).filter(|v| words.contains(v)) {
            return word;
        }
    }
    s
}
struct Record {
    account: Option<String>,
    epoch: u64,
    order: u64,
}
/// A separate authority instance is required per authenticated profile.
pub struct Accounts {
    profile: String,
    records: BTreeMap<String, Record>,
    serial: u64,
    barrier: u64,
}
impl Accounts {
    pub fn new(profile: &str) -> Self {
        Self {
            profile: profile.into(),
            records: BTreeMap::new(),
            serial: 0,
            barrier: 0,
        }
    }
    pub fn profile(&self) -> &str {
        &self.profile
    }
    pub fn account_report_order(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
    pub fn remember_account(
        &mut self,
        name: &str,
        args: &Value,
        account: Option<&str>,
        order: u64,
    ) {
        let Some((connector, _)) = parse_connector_name(name) else {
            return;
        };
        if !args["connector_alias"].is_null() || order <= self.barrier || order > self.serial {
            return;
        }
        let connector = connector.to_lowercase();
        let account = account
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let existing = self.records.get(&connector);
        if existing.is_some_and(|r| order < r.order) {
            return;
        }
        let epoch = existing
            .filter(|r| r.account == account)
            .map(|r| r.epoch)
            .unwrap_or_else(|| self.account_report_order());
        self.records.insert(
            connector,
            Record {
                account,
                epoch,
                order,
            },
        );
    }
    pub fn forget_accounts(&mut self, names: Option<&[String]>) {
        let barrier = self.account_report_order();
        if let Some(names) = names {
            for name in names {
                self.records.insert(
                    name.to_lowercase(),
                    Record {
                        account: None,
                        epoch: barrier,
                        order: barrier,
                    },
                );
            }
        } else {
            self.barrier = barrier;
            self.records.clear();
        }
    }
    pub fn effect_summary(&self, name: &str, args: &Value) -> Option<Effect> {
        if !args.is_object() {
            return None;
        }
        let (connector, tool) = parse_connector_name(name)?;
        let connector = connector.to_lowercase();
        let operation = tool.to_uppercase();
        let prefix = connector.to_uppercase() + "_";
        let tool = operation.strip_prefix(&prefix).unwrap_or(&operation);
        let words: Vec<_> = tool
            .split('_')
            .filter(|s| !s.is_empty())
            .map(stem)
            .collect();
        let has = |s: &str| words.contains(&s);
        if ["GET", "LIST", "FETCH", "SEARCH"].iter().any(|s| has(s)) {
            return None;
        }
        // Email parsing is for defensive disclosure only. No email transport is provided.
        let email = matches!(connector.as_str(), "gmail" | "outlook");
        let (action, reversible) = if email {
            if has("SEND") {
                (SEND, Some(false))
            } else if has("PURGE") || has("EMPTY") && has("TRASH") || has("DELETE") && !has("TRASH")
            {
                (DELETE, Some(false))
            } else if has("DRAFT") {
                if !(has("CREATE") || has("UPDATE") || has("SAVE")) {
                    return None;
                }
                let known = matches!(
                    (connector.as_str(), tool),
                    ("gmail", "CREATE_EMAIL_DRAFT" | "UPDATE_DRAFT")
                        | (
                            "outlook",
                            "CREATE_DRAFT" | "CREATE_DRAFT_REPLY" | "UPDATE_DRAFT"
                        )
                );
                (DRAFT, known.then_some(true))
            } else if has("REPLY") || has("FORWARD") {
                (SEND, Some(false))
            } else {
                return None;
            }
        } else if matches!(
            connector.as_str(),
            "slack" | "teams" | "msteams" | "google_chat" | "googlechat" | "line" | "a2a"
        ) {
            if has("DELETE") {
                (DELETE, Some(false))
            } else if has("SEND")
                || has("POST")
                || has("MESSAGE") && (has("SCHEDULE") || has("UPDATE"))
            {
                (SEND, Some(false))
            } else {
                return None;
            }
        } else {
            return None;
        };
        let mut recipients = vec![];
        let mut read = true;
        for &key in if email { RECIPIENTS } else { CHANNELS } {
            read &= collect_one(&args[key], &mut recipients);
        }
        let mut unreadable = if email || action == SEND {
            attachments(args)
        } else {
            vec![]
        };
        if !read {
            unreadable.push("some recipients".into());
        }
        let indirect = email && (has("REPLY") || INDIRECT.iter().any(|k| !args[*k].is_null()));
        if indirect {
            unreadable.push(
                if has("DRAFT") || !args["draft_id"].is_null() || !args["draftId"].is_null() {
                    "draft recipients"
                } else {
                    "thread recipients"
                }
                .into(),
            );
        }
        let record = self
            .records
            .get(&connector)
            .filter(|_| args["connector_alias"].is_null());
        Some(Effect {
            action,
            reversible,
            connector,
            operation,
            recipients,
            unreadable,
            complete: read && !indirect && reversible.is_some(),
            account: record.and_then(|r| r.account.clone()),
            epoch: record.map(|r| r.epoch),
        })
    }
}
fn selectors(args: &Value) -> Value {
    let mut chosen = json!({});
    for &key in RECIPIENTS
        .iter()
        .chain(ATTACHMENTS)
        .chain(CHANNELS)
        .chain(INDIRECT)
        .chain(EXTRA)
    {
        if let Some(v) = args.get(key) {
            chosen[key] = v.clone();
        }
    }
    chosen
}
pub struct ApprovalSnapshot {
    name: String,
    effect: Effect,
    selectors: Value,
    profile: String,
}
impl ApprovalSnapshot {
    pub fn capture(accounts: &Accounts, name: &str, args: &Value) -> Option<Self> {
        Some(Self {
            name: name.into(),
            effect: accounts.effect_summary(name, args)?,
            selectors: selectors(args),
            profile: accounts.profile.clone(),
        })
    }
    pub fn effect(&self) -> &Effect {
        &self.effect
    }
    pub fn changed_by(&self, accounts: &Accounts, args: &Value) -> bool {
        self.selectors != selectors(args)
            || accounts.profile != self.profile
            || accounts.effect_summary(&self.name, args).as_ref() != Some(&self.effect)
    }
    pub fn report_refusal(&self, reported: Option<&str>) -> bool {
        self.effect.account.as_deref().is_some_and(|old| {
            reported
                .map(str::trim)
                .is_some_and(|v| !v.is_empty() && v != old)
        })
    }
}
crate::native::records::record! {
    pub struct AccountRecord {
        account: Option<String>,
        token: i64,
        order: i64,
    }
}

crate::native::inputs::fields! {
    Arguments {
        connector_alias,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        address,
        email,
        filename,
        name,
        path,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Words {
        delete ["DELETE"],
        draft ["DRAFT"],
        message ["MESSAGE"],
        purge ["PURGE"],
        reply ["REPLY"],
        send ["SEND"],
        trash ["TRASH"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Item {
        email_or_address ["email", "address"],
        emailaddress_or_email_address ["emailAddress", "email_address"],
        name_or_filename_or_path_or_s3key ["name", "filename", "path", "s3key"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Effect {
        action,
        recipients,
        reversible,
    }
    Item {
        s3key || "attachment",
    }
}

crate::native::inputs::checks! {
    Arguments {
        connector_alias_is_not_null ["connector_alias"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_epoch_prevents_reuse() {
        let name = "connectors__slack__POST_MESSAGE";
        let args = json!({"channel":"room"});
        let mut a = Accounts::new("local");
        let order = a.account_report_order();
        a.remember_account(name, &args, Some("alice"), order);
        let snap = ApprovalSnapshot::capture(&a, name, &args).unwrap();
        assert!(snap.effect().reusable());
        assert!(snap.changed_by(&a, &json!({"channel":"room","thread_ts":"1"})));
        a.forget_accounts(None);
        a.remember_account(name, &args, Some("alice"), order);
        assert!(snap.changed_by(&a, &args));
        assert!(a
            .effect_summary("connectors__slack__GET_MESSAGES", &args)
            .is_none());
    }
}
