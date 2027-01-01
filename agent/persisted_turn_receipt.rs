//! Bind receipts to committed row identities. Repeated text is never an identity.
use serde_json::{json, Value};
use std::collections::HashSet;
pub fn committed_row_id(message: &Value) -> Option<i64> {
    message["_row_id"]
        .as_i64()
        .filter(|id| *id > 0 && message["_db_persisted"] == true)
}
fn final_row_id(last: &Value, raw: &Value, status: &str) -> Option<i64> {
    if status != "complete"
        || last["role"] != "assistant"
        || last["content"] != *raw
        || last["tool_calls"].as_array().is_some_and(|v| !v.is_empty())
    {
        return None;
    }
    committed_row_id(last)
}
pub struct TurnReceipt<'a> {
    pub history: &'a [Value],
    pub start: i64,
    pub raw: &'a Value,
    pub status: &'a str,
    pub compression_unchanged: bool,
    pub turn_uids: &'a HashSet<String>,
}
impl TurnReceipt<'_> {
    pub fn persisted_turn_receipt(
        &self,
        messages: &[Value],
        prefix_matches: impl Fn(&Value, &Value) -> bool,
    ) -> Option<Value> {
        let detached = self.start == -1;
        let tail: Vec<_> = if detached {
            messages
                .iter()
                .filter(|m| {
                    m["role"] != "user"
                        && m["message_uid"]
                            .as_str()
                            .is_some_and(|uid| !uid.is_empty() && self.turn_uids.contains(uid))
                })
                .collect()
        } else {
            let rows = messages.get(usize::try_from(self.start).ok()?..)?;
            let anchor = rows.first()?;
            if anchor["role"] != "user" {
                return None;
            }
            let id = committed_row_id(anchor);
            if self
                .history
                .iter()
                .any(|r| std::ptr::eq(r, anchor) || id.is_some() && committed_row_id(r) == id)
            {
                return None;
            }
            rows.iter().collect()
        };
        let ids: Vec<_> = tail.iter().filter_map(|m| committed_row_id(m)).collect();
        if ids.is_empty() {
            return None;
        }
        let mut receipt = json!({"row_ids":ids,"complete":false});
        let end = final_row_id(tail.last()?, self.raw, self.status);
        if let Some(id) = end {
            receipt["final_assistant_row_id"] = json!(id)
        }
        if detached {
            return Some(receipt);
        }
        if let Some(id) = committed_row_id(tail[0]) {
            receipt["user_row_id"] = json!(id)
        }
        let users: Option<Vec<_>> = tail
            .iter()
            .filter(|r| r["role"] == "user" && r["display_kind"] != "hidden")
            .map(|r| committed_row_id(r))
            .collect();
        if let Some(users) = users.filter(|v| !v.is_empty()) {
            receipt["user_row_ids"] = json!(users)
        }
        let prefix = self.start as usize == self.history.len()
            && self
                .history
                .iter()
                .zip(messages)
                .all(|(x, y)| prefix_matches(x, y));
        receipt["complete"] = json!(
            prefix
                && self.compression_unchanged
                && ids.len() == tail.len()
                && tail.iter().filter(|r| r["role"] == "user").count() == 1
                && end.is_some()
        );
        Some(receipt)
    }
}

crate::native::inputs::fields! {
    Message {
        display_kind,
        role,
        row_id ["_row_id"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Last {
        content,
        role,
        tool_calls,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Receipt {
        final_assistant_row_id ["final_assistant_row_id"],
    }
}

crate::native::inputs::assign! {
    Receipt {
        set_complete ["complete"],
        set_final_assistant_row_id ["final_assistant_row_id"],
        set_user_row_id ["user_row_id"],
        set_user_row_ids ["user_row_ids"],
    }
}

crate::native::inputs::checks! {
    Last {
        role_is_assistant ["role"] eq => "assistant",
    }
    Message {
        display_kind_is_not_hidden ["display_kind"] ne => "hidden",
        role_is_user ["role"] eq => "user",
    }
}
